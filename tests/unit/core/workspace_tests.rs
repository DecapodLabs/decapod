// Moved from src/decapod/core/workspace.rs
use super::*;
use std::path::Path;
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git command should start");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn test_extract_task_ids_from_branch() {
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/bugs-01kvtvsvteg1t4ds"),
        vec!["bugs_01kvtvsvteg1t4ds".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/feat-01kvtvsvteg1t4ds-1782239277"),
        vec!["feat_01kvtvsvteg1t4ds".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/todo-01kvtr-plus-2-1782239277"),
        vec!["todo_01kvtr".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/bugs_01kvtvsvteg1t4ds"),
        vec!["bugs_01kvtvsvteg1t4ds".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/code-01kvw852x5g72pmc"),
        vec!["code_01kvw852x5g72pmc".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/aiml-01kvw852x5g72pmc"),
        vec!["aiml_01kvw852x5g72pmc".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/unknown/some-feature-branch"),
        Vec::<String>::new()
    );
}

#[test]
fn branch_topic_after_generated_task_id() {
    let task = "docs_01m8s3txnqf6zbsw";
    assert_eq!(
        extract_task_ids_from_branch(
            "agent/codex-issue-iteration/docs_01m8s3txnqf6zbsw-docs-autosync-recovery"
        ),
        vec![task]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/worker/docs_01m8s3txnqf6zbsw-code_654321"),
        vec!["code_654321", task]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/worker/docs-01m8s3txnqf6zbsw-feat-01m8s4q6459mwagy"),
        vec![task, "feat_01m8s4q6459mwagy"]
    );
    assert_eq!(
        extract_task_ids_from_branch("docs_01m8s3txnqf6zbsw-docs-autosync"),
        vec![task, "docs_autosync"]
    );
}

#[test]
fn branch_task_ids_do_not_match_inside_agent_names() {
    assert_eq!(
        extract_task_ids_from_branch("agent/docs-bootstrap/docs_01m776mqcq5g06tx-first-proof"),
        vec!["docs_01m776mqcq5g06tx".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/bugs_123456/docs_654321-code_987654"),
        vec!["code_987654".to_string(), "docs_654321".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/docs-bootstrap/unbound"),
        Vec::<String>::new()
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/docs_123456"),
        vec!["docs_123456".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/release-pr-validation/bugs_01m4pf92p0r108x1"),
        vec!["bugs_01m4pf92p0r108x1".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/pr-validation/notbugs_123456"),
        Vec::<String>::new()
    );
    assert_eq!(
        extract_task_ids_from_branch("agent/worker/BUGS_123456-code_654321"),
        vec!["bugs_123456".to_string(), "code_654321".to_string()]
    );
    assert_eq!(
        extract_task_ids_from_branch("r_123456"),
        vec!["r_123456".to_string()]
    );
}

#[test]
fn extract_task_ids_from_branch_reuses_compiled_regex_across_repeated_calls() {
    let samples = [
        (
            "agent/antigravity-decapod-2116/bugs_01m9gqranw19gr10-project-check-timeout-2116",
            vec!["bugs_01m9gqranw19gr10".to_string()],
        ),
        (
            "agent/worker/docs-01m8s3txnqf6zbsw-feat-01m8s4q6459mwagy",
            vec![
                "docs_01m8s3txnqf6zbsw".to_string(),
                "feat_01m8s4q6459mwagy".to_string(),
            ],
        ),
        ("agent/docs-bootstrap/unbound", Vec::new()),
        (
            "agent/worker/BUGS_123456-code_654321",
            vec!["bugs_123456".to_string(), "code_654321".to_string()],
        ),
        (
            "docs_01m8s3txnqf6zbsw-docs-autosync",
            vec![
                "docs_01m8s3txnqf6zbsw".to_string(),
                "docs_autosync".to_string(),
            ],
        ),
        ("agent/unknown/some-feature-branch", Vec::new()),
    ];
    for _ in 0..50 {
        for (branch, expected) in &samples {
            assert_eq!(&extract_task_ids_from_branch(branch), expected);
        }
    }
}

#[test]
fn stale_workspace_dirty_check_collapses_untracked_directories() {
    assert!(
        WORKTREE_DIRTY_STATUS_ARGS.contains(&"--untracked-files=normal"),
        "stale workspace classification must collapse untracked directories"
    );
    assert!(
        !WORKTREE_DIRTY_STATUS_ARGS.contains(&"--untracked-files=all"),
        "stale workspace classification must not recursively enumerate untracked trees"
    );
}

#[test]
fn prune_inventory_preserves_current_unpublished_and_unknown_workspaces() {
    let tmp = tempdir().expect("tempdir");
    let main = tmp.path().join("main");
    std::fs::create_dir_all(&main).expect("create main repo");
    git(&main, &["init", "-q", "-b", "master"]);
    git(&main, &["config", "user.email", "test@test.com"]);
    git(&main, &["config", "user.name", "Test"]);
    std::fs::write(main.join("README.md"), "base\n").expect("write base");
    git(&main, &["add", "README.md"]);
    git(&main, &["commit", "-m", "base"]);

    let store_root = main.join(".decapod").join("data");
    std::fs::create_dir_all(&store_root).expect("create data");
    todo::initialize_todo_db(&store_root).expect("initialize todo db");

    let workspace = main
        .join(".decapod")
        .join("workspaces")
        .join("stale-workspace");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "agent/stale-workspace",
            workspace.to_str().expect("workspace path"),
        ],
    );

    let unpublished = workspace.with_file_name("unpublished workspace");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "agent/unpublished-workspace",
            unpublished.to_str().expect("unpublished path"),
        ],
    );
    std::fs::write(unpublished.join("README.md"), "unpublished\n").expect("write update");
    git(&unpublished, &["commit", "-am", "unpublished edit"]);

    let unknown = workspace.with_file_name("unknown-workspace");
    std::fs::create_dir(&unknown).expect("create unknown workspace");

    let report = prune_workspaces_report_with_process_dir(&main, true, Some(&workspace))
        .expect("prune report");
    assert!(workspace.exists(), "current workspace must be preserved");
    assert!(
        report.skipped.iter().any(|candidate| candidate
            .path
            .ends_with(".decapod/workspaces/stale-workspace")
            && !Path::new(&candidate.path).is_absolute()
            && candidate.reason == "current_workspace"),
        "current workspace must be visible in the prune report: {report:?}"
    );
    assert!(
        unpublished.is_dir()
            && report
                .skipped
                .iter()
                .all(|candidate| !candidate.path.ends_with("unpublished workspace")),
        "registered unpublished workspace must not be misclassified: {report:?}"
    );
    assert!(unknown.is_dir());
    assert!(
        report
            .skipped
            .iter()
            .any(|candidate| candidate.path.ends_with("unknown-workspace")
                && candidate.reason == "unregistered_workspace"),
        "unknown workspace must be preserved: {report:?}"
    );
    assert!(report.pruned.is_empty(), "no fixture workspace is eligible");
}

#[test]
fn detects_remote_default_base_branch() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::write(tmp.path().join("README.md"), "# project\n").expect("write readme");
    git(tmp.path(), &["add", "README.md"]);
    git(tmp.path(), &["commit", "-m", "initial"]);
    git(tmp.path(), &["branch", "-M", "main"]);
    git(
        tmp.path(),
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:example/project.git",
        ],
    );
    git(
        tmp.path(),
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git(
        tmp.path(),
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    assert_eq!(detect_base_branch(tmp.path()).as_deref(), Some("main"));
}

#[test]
fn detects_no_base_branch_outside_git_without_failing() {
    let tmp = tempdir().expect("tempdir");

    assert_eq!(detect_base_branch(tmp.path()), None);
}

#[test]
fn merge_preflight_reports_reconciliation_paths() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    let projection = ".decapod/managed/specs/INTENT.md";
    let authored = ".decapod/managed/specs/INTERFACES.md";
    std::fs::create_dir_all(root.join(".decapod/managed/specs")).expect("managed spec directory");
    let write_version = |version: &str| {
        let attestation = format!(
            "<!-- decapod:codebase-attestation:start -->\n{version}\n<!-- decapod:codebase-attestation:end -->\n"
        );
        let files = [
            ("file.txt", version.to_owned()),
            (".decapod/governance.json", version.to_owned()),
            (".decapod/config.toml", version.to_owned()),
            (".decapod/managed/.manifest.json", version.to_owned()),
            (
                projection,
                format!("Same authored intent.\n\n{attestation}"),
            ),
            (
                authored,
                format!("Authored interface {version}.\n\n{attestation}"),
            ),
        ];
        for (path, body) in files {
            std::fs::write(root.join(path), body).expect("write fixture");
        }
    };
    git(root, &["init", "-q"]);
    git(root, &["config", "user.email", "test@test.com"]);
    git(root, &["config", "user.name", "Test"]);
    write_version("fork");
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "initial"]);
    git(root, &["branch", "-M", "main"]);
    git(root, &["checkout", "-b", "feature"]);
    write_version("candidate");
    git(root, &["commit", "-am", "feature"]);
    git(root, &["checkout", "main"]);
    write_version("target");
    git(root, &["commit", "-am", "base update"]);
    git(root, &["checkout", "feature"]);

    let before_objects = git_output(root, &["count-objects", "-v"]).expect("read objects");
    let before_index = git_output(root, &["ls-files", "--stage"]).expect("read index");
    let error = check_merge_conflicts(root, "main")
        .expect_err("conflict expected")
        .to_string();
    assert_eq!(
        git_output(root, &["count-objects", "-v"]).unwrap(),
        before_objects
    );
    assert_eq!(
        git_output(root, &["ls-files", "--stage"]).unwrap(),
        before_index
    );

    for expected in [
        "PR_MERGE_CONFLICT",
        "rebase or merge main",
        "managed_spec_projection \".decapod/managed/specs/INTENT.md\"",
        "authored_spec_review \".decapod/managed/specs/INTERFACES.md\"",
        "managed_spec_manifest \".decapod/managed/.manifest.json\"",
        "governance_lineage \".decapod/governance.json\"",
        "reviewed_configuration \".decapod/config.toml\"",
        "source_conflict \"file.txt\"",
    ] {
        assert!(error.contains(expected), "missing {expected}: {error}");
    }
    assert!(
        git_output(root, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    );
    assert!(git_output(root, &["rev-parse", "--verify", "MERGE_HEAD"]).is_none());
}

#[test]
fn merge_preview_preserves_objects_from_linked_worktree() {
    let tmp = tempdir().expect("tempdir");
    let repo = tmp.path().join("repo with spaces");
    std::fs::create_dir_all(&repo).expect("create repo dir");
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "test@test.com"]);
    git(&repo, &["config", "user.name", "Test"]);
    std::fs::write(repo.join("guide.md"), "fork\n").expect("write fork");
    git(&repo, &["add", "guide.md"]);
    git(&repo, &["commit", "-m", "initial"]);
    git(&repo, &["branch", "-M", "main"]);

    let wt = tmp.path().join("linked worktree");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            "feature",
            wt.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(wt.join("guide.md"), "candidate\n").expect("write candidate");
    git(&wt, &["commit", "-am", "candidate"]);
    std::fs::write(repo.join("guide.md"), "target\n").expect("write target");
    git(&repo, &["commit", "-am", "target"]);

    let before_objects = git_output(&repo, &["count-objects", "-v"]).expect("objects");
    let before_index = git_output(&wt, &["ls-files", "--stage"]).expect("index");
    let preview =
        crate::core::workspace_reconcile::preview_workspace_reconciliation(&wt, Some("main"))
            .expect("preview");
    assert_eq!(
        preview.status,
        crate::core::workspace_reconcile::ReconciliationStatus::ManualResolutionRequired
    );
    assert!(!preview.mutated);
    assert_eq!(preview.blocking_paths, vec!["guide.md".to_string()]);
    assert_eq!(
        git_output(&repo, &["count-objects", "-v"]).unwrap(),
        before_objects
    );
    assert_eq!(
        git_output(&wt, &["ls-files", "--stage"]).unwrap(),
        before_index
    );
    assert!(
        git_output(&wt, &["status", "--porcelain"])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn managed_spec_3way_merge_retains_disjoint_authored_prose_and_blocks_overlap() {
    let before = "# Spec\n\n## Alpha\nOriginal alpha.\n\n## Beta\nOriginal beta.\n\n<!-- decapod:codebase-attestation:start -->\n- Repository signal fingerprint: `fork`\n<!-- decapod:codebase-attestation:end -->\n";
    let candidate = "# Spec\n\n## Alpha\nCandidate alpha update.\n\n## Beta\nOriginal beta.\n\n<!-- decapod:codebase-attestation:start -->\n- Repository signal fingerprint: `candidate`\n<!-- decapod:codebase-attestation:end -->\n";
    let target = "# Spec\n\n## Alpha\nOriginal alpha.\n\n## Beta\nAccepted target beta update.\n\n<!-- decapod:codebase-attestation:start -->\n- Repository signal fingerprint: `target`\n<!-- decapod:codebase-attestation:end -->\n";

    let merged =
        crate::core::workspace_reconcile::try_merge_managed_spec_blobs(before, candidate, target)
            .expect("disjoint authored edits + attestation churn must merge cleanly");
    assert!(merged.contains("Candidate alpha update."));
    assert!(merged.contains("Accepted target beta update."));
    assert!(!merged.contains("<<<<<<<"));

    let overlapping_target = "# Spec\n\n## Alpha\nConflicting target alpha update.\n\n## Beta\nOriginal beta.\n\n<!-- decapod:codebase-attestation:start -->\n- Repository signal fingerprint: `target`\n<!-- decapod:codebase-attestation:end -->\n";
    assert!(
        crate::core::workspace_reconcile::try_merge_managed_spec_blobs(
            before,
            candidate,
            overlapping_target,
        )
        .is_none(),
        "overlapping authored edits must require explicit review"
    );
}

#[test]
fn resolve_base_branch_prefers_explicit_value_then_repository_metadata() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::write(tmp.path().join("README.md"), "# project\n").expect("write readme");
    git(tmp.path(), &["add", "README.md"]);
    git(tmp.path(), &["commit", "-m", "initial"]);
    git(tmp.path(), &["branch", "-M", "main"]);

    assert_eq!(resolve_base_branch(tmp.path(), Some("release")), "release");
    assert_eq!(resolve_base_branch(tmp.path(), None), "main");
}

#[cfg(unix)]
#[test]
fn registration_checks_exact_physical_checkout_without_relisting_siblings() {
    let tmp = tempdir().unwrap();
    let main = tmp.path().join("main");
    std::fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(
        &main,
        &[
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "user.name=Test",
            "commit",
            "--allow-empty",
            "-qm",
            "root",
        ],
    );
    let linked = tmp.path().join("linked checkout");
    git(
        &main,
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
    );
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&linked, &alias).unwrap();
    let observed = observe_checkout(&alias);
    assert!(observed.registered);
    assert_eq!(observed.worktree_id, observe_checkout(&linked).worktree_id);
    assert!(is_registered_worktree_id(&main, &observed.worktree_id));
    assert!(!is_registered_worktree_id(
        &main,
        &format!("{}-other", observed.worktree_id)
    ));
    assert!(is_registered_worktree_id(
        &tmp.path().join("unavailable"),
        &observed.worktree_id
    ));
    std::fs::rename(&linked, tmp.path().join("away")).unwrap();
    assert!(!is_registered_worktree_id(&main, &observed.worktree_id));
    std::fs::create_dir(&linked).unwrap();
    assert!(!is_registered_worktree_id(&main, &observed.worktree_id));
    assert!(is_registered_worktree_id(
        &main,
        &observe_checkout(&main).worktree_id
    ));
}

#[test]
fn worktree_creation_starts_from_resolved_base_branch() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::create_dir_all(tmp.path().join(".decapod")).expect("create .decapod");
    std::fs::write(
        tmp.path().join(".decapod/config.toml"),
        "[repo]\nbase_branch = \"main\"\n[workspace]\nmin_free_bytes = 0\n",
    )
    .expect("write config");
    std::fs::write(tmp.path().join("README.md"), "main\n").expect("write readme");
    git(tmp.path(), &["add", "README.md", ".decapod/config.toml"]);
    git(tmp.path(), &["commit", "-m", "initial"]);
    git(tmp.path(), &["branch", "-M", "main"]);
    git(tmp.path(), &["checkout", "-b", "unrelated"]);
    std::fs::write(tmp.path().join("README.md"), "unrelated\n").expect("write unrelated");
    git(tmp.path(), &["commit", "-am", "unrelated"]);

    let worktree = create_worktree(tmp.path(), "agent/test-base", "agent", "scope", "main")
        .expect("worktree should be created from base")
        .0;
    let head = Command::new("git")
        .args(["-C", worktree.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("read worktree head");
    let base = Command::new("git")
        .args(["-C", tmp.path().to_str().unwrap(), "rev-parse", "main"])
        .output()
        .expect("read base head");
    assert_eq!(head.stdout, base.stdout);
}

#[test]
fn test_resolve_publish_remote_skips_local_clone_origin() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q"]);
    git(
        tmp.path(),
        &["remote", "add", "origin", "/tmp/decapod-root-clone"],
    );
    git(
        tmp.path(),
        &[
            "remote",
            "add",
            "upstream",
            "git@github.com:DecapodLabs/decapod.git",
        ],
    );

    let remote = resolve_publish_remote(tmp.path()).expect("network remote");
    assert_eq!(
        remote,
        PublishRemote {
            name: "upstream".to_string(),
            url: "git@github.com:DecapodLabs/decapod.git".to_string(),
        }
    );
}

#[test]
fn test_resolve_publish_remote_fails_closed_without_network_remote() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q"]);
    git(
        tmp.path(),
        &["remote", "add", "origin", "/tmp/decapod-root-clone"],
    );

    let error = resolve_publish_remote(tmp.path()).expect_err("local remote must not publish");
    let message = error.to_string();
    assert!(message.contains("no network-capable git remote"));
    assert!(message.contains("No commit was pushed"));
}

#[test]
fn resolve_publish_remote_walks_local_clone_parent_for_github() {
    let tmp = tempdir().expect("tempdir");
    let parent = tmp.path().join("parent");
    let clone = tmp.path().join("clone");
    std::fs::create_dir_all(&parent).expect("parent");
    std::fs::create_dir_all(&clone).expect("clone");
    git(&parent, &["init", "-q"]);
    git(&parent, &["config", "user.email", "test@test.com"]);
    git(&parent, &["config", "user.name", "Test"]);
    git(
        &parent,
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:DecapodLabs/decapod.git",
        ],
    );
    git(&clone, &["init", "-q"]);
    git(&clone, &["config", "user.email", "test@test.com"]);
    git(&clone, &["config", "user.name", "Test"]);
    git(
        &clone,
        &[
            "remote",
            "add",
            "origin",
            parent.to_str().expect("parent path"),
        ],
    );

    let remote = resolve_publish_remote(&clone).expect("inherit parent GitHub remote");
    assert_eq!(remote.name, "upstream");
    assert_eq!(remote.url, "git@github.com:DecapodLabs/decapod.git");
    let listed = Command::new("git")
        .args([
            "-C",
            clone.to_str().unwrap(),
            "remote",
            "get-url",
            "upstream",
        ])
        .output()
        .expect("get-url");
    assert!(listed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout).trim(),
        "git@github.com:DecapodLabs/decapod.git"
    );
}

#[test]
fn host_repo_from_canonical_workspace_walks_out_of_local_clone() {
    let tmp = tempdir().expect("tempdir");
    let host = tmp.path().join("host");
    let workspace = host
        .join(".decapod")
        .join("workspaces")
        .join("agent-unknown-bugs-01kztestxx");
    std::fs::create_dir_all(&workspace).expect("workspace");
    assert_eq!(
        host_repo_from_canonical_workspace(&workspace).expect("host"),
        std::fs::canonicalize(&host).unwrap_or(host)
    );
}

#[test]
fn find_workspace_for_task_matches_hyphenated_todo_id() {
    let tmp = tempdir().expect("tempdir");
    let host = tmp.path();
    let workspace = host
        .join(".decapod")
        .join("workspaces")
        .join("agent-unknown-bugs-01kztestxx-01ab");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let found = find_workspace_for_task(host, "bugs_01kztestxx").expect("found");
    assert_eq!(
        std::fs::canonicalize(found).unwrap(),
        std::fs::canonicalize(workspace).unwrap()
    );
}

#[test]
fn publish_push_failure_requires_fast_forward_reconciliation_without_force_push() {
    let message = publish_push_failure(
        " ! [rejected] feature -> feature (non-fast-forward)\nerror: failed to push some refs",
        "feature",
        "origin",
    );

    assert!(message.contains("requires a fast-forward push"));
    assert!(message.contains("never force-pushes"));
    assert!(message.contains("Do not run `git push --force`"));
    assert!(message.contains("rerun `decapod validate`"));
    assert!(message.contains("retry `decapod workspace publish`"));
}

#[test]
fn validation_artifact_publish_gate_requires_trajectory_and_receipt() {
    let tmp = tempdir().expect("tempdir");

    let error = verify_validation_artifacts_for_publish(tmp.path())
        .expect_err("publication must require the trajectory artifact");

    assert!(error.to_string().contains("missing trajectory cookie"));
}

#[test]
fn required_governance_artifacts_must_be_present_and_valid() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", "master"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::write(tmp.path().join("README.md"), "base\n").expect("write base");
    git(tmp.path(), &["add", "README.md"]);
    git(tmp.path(), &["commit", "-m", "base"]);
    git(tmp.path(), &["checkout", "-q", "-b", "feature"]);

    crate::core::governance_document::migrate(tmp.path())
        .expect("initialize empty canonical document");
    git(
        tmp.path(),
        &["add", crate::core::governance_document::GOVERNANCE_PATH],
    );
    git(
        tmp.path(),
        &[
            "commit",
            "-m",
            "governance document missing required sections",
        ],
    );

    let error = ensure_required_governance_artifacts_in_pr(tmp.path(), "master")
        .expect_err("publication must reject incomplete governance sections");
    let message = error.to_string();
    assert!(message.contains(".decapod/governance.json"), "{message}");
    assert!(
        message.contains("missing") || message.contains("invalid"),
        "{message}"
    );
}

#[test]
fn project_pr_must_update_normalized_governance_vs_base() {
    // Inherited governance cannot establish the new PR boundary or provide
    // checkpoint coverage of newly authored work.
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", "master"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);

    std::fs::write(tmp.path().join("README.md"), "base\n").expect("write base");
    std::fs::write(tmp.path().join(".gitignore"), ".decapod/data/\n").expect("ignore runtime");
    git(tmp.path(), &["add", "."]);
    git(tmp.path(), &["commit", "-m", "initial base"]);
    let receipt = publication::tests::current_receipt_fixture(tmp.path());
    publication::tests::save_receipt(tmp.path(), &receipt);
    git(tmp.path(), &["add", "."]);
    git(tmp.path(), &["commit", "-m", "base with valid governance"]);
    git(tmp.path(), &["checkout", "-q", "-b", "feature"]);

    std::fs::write(tmp.path().join("app.txt"), "feature work\n").expect("write app");
    git(tmp.path(), &["add", "app.txt"]);
    git(tmp.path(), &["commit", "-m", "app change only"]);

    let error = ensure_required_governance_artifacts_in_pr(tmp.path(), "master")
        .expect_err("app-only PR without governance updates must fail");
    let message = error.to_string();
    assert!(message.contains("not included in the PR diff"), "{message}");
}

#[test]
fn test_github_repo_slug_supports_common_remote_forms() {
    assert_eq!(
        github_repo_slug("git@github.com:DecapodLabs/decapod.git"),
        Some("DecapodLabs/decapod".to_string())
    );
    assert_eq!(
        github_repo_slug("https://github.com/DecapodLabs/decapod.git"),
        Some("DecapodLabs/decapod".to_string())
    );
    assert_eq!(github_repo_slug("/tmp/decapod-root-clone"), None);
}

#[test]
fn material_specs_publish_gate_rejects_fingerprint_only_refresh() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", "master"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);

    let specs = tmp.path().join(".decapod/managed/specs");
    std::fs::create_dir_all(&specs).expect("specs dir");
    let intent = specs.join("INTENT.md");
    let base_body = "# Intent\n\nBaseline contract.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `aaa`\n<!-- decapod:codebase-attestation:end -->\n";
    std::fs::write(&intent, base_body).expect("write intent");
    for name in [
        "README.md",
        "ARCHITECTURE.md",
        "INTERFACES.md",
        "VALIDATION.md",
        "SEMANTICS.md",
        "OPERATIONS.md",
        "SECURITY.md",
    ] {
        std::fs::write(specs.join(name), format!("# {name}\n\nBaseline.\n")).expect("write spec");
    }
    git(tmp.path(), &["add", "."]);
    git(tmp.path(), &["commit", "-m", "base"]);
    git(tmp.path(), &["checkout", "-q", "-b", "feature"]);

    // Fingerprint-only attestation churn must fail publication.
    std::fs::write(&intent, base_body.replace("`aaa`", "`bbb`")).expect("fingerprint only");
    git(tmp.path(), &["add", "."]);
    git(tmp.path(), &["commit", "-m", "fingerprint only"]);

    let error = ensure_material_specs_change_in_pr(tmp.path(), "master")
        .expect_err("fingerprint-only living specs must fail publish");
    let message = error.to_string();
    assert!(message.contains("FINGERPRINT_ONLY_SPECS"), "{message}");

    // Material authored rewrite must pass.
    std::fs::write(
        &intent,
        "# Intent\n\nBaseline contract plus material rewrite for #1183.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `bbb`\n<!-- decapod:codebase-attestation:end -->\n",
    )
    .expect("material rewrite");
    git(tmp.path(), &["add", "."]);
    git(tmp.path(), &["commit", "-m", "material rewrite"]);
    ensure_material_specs_change_in_pr(tmp.path(), "master")
        .expect("material living-spec rewrite must pass publish gate");
}

#[test]
fn canonical_workspace_path_requires_consecutive_decapod_workspaces() {
    assert!(is_canonical_decapod_workspace_path(Path::new(
        "/repo/.decapod/workspaces/agent-task"
    )));
    assert!(!is_canonical_decapod_workspace_path(Path::new(
        "/repo/.decapod/bar/workspaces/agent-task"
    )));
    assert!(!is_canonical_decapod_workspace_path(Path::new("/repo")));
    assert!(!is_canonical_decapod_workspace_path(Path::new(
        "/tmp/.decapod-workspaces/agent-task"
    )));
}

fn protected_root_blocks_projection_mutation(default_branch: &str) {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", default_branch]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::write(tmp.path().join("README.md"), "root\n").expect("write readme");
    git(tmp.path(), &["add", "README.md"]);
    git(tmp.path(), &["commit", "-m", "init"]);

    let error = ensure_isolated_workspace_for_projection_mutation(tmp.path())
        .expect_err("protected root must fail closed");
    let message = error.to_string();
    assert!(message.contains("workspace_required"), "{message}");
    assert!(message.contains(".decapod/managed/specs"), "{message}");
}

#[test]
fn protected_master_root_cannot_mutate_managed_specs() {
    protected_root_blocks_projection_mutation("master");
}

#[test]
fn protected_main_root_cannot_mutate_managed_specs() {
    protected_root_blocks_projection_mutation("main");
}

#[test]
fn claimed_decapod_worktree_can_mutate_managed_specs() {
    let tmp = tempdir().expect("tempdir");
    let main = tmp.path().join("main");
    std::fs::create_dir_all(&main).expect("main");
    git(&main, &["init", "-q", "-b", "master"]);
    git(&main, &["config", "user.email", "test@test.com"]);
    git(&main, &["config", "user.name", "Test"]);
    std::fs::write(main.join("README.md"), "root\n").expect("write readme");
    git(&main, &["add", "README.md"]);
    git(&main, &["commit", "-m", "init"]);

    let wt = main.join(".decapod").join("workspaces").join("agent-task");
    std::fs::create_dir_all(wt.parent().unwrap()).expect("workspaces dir");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/task",
            wt.to_str().unwrap(),
        ],
    );

    ensure_isolated_workspace_for_projection_mutation(&wt)
        .expect("claimed Decapod worktree must be allowed to refresh specs");
}

#[test]
fn code_pr_without_managed_specs_fails_projection_inventory() {
    let tmp = tempdir().expect("tempdir");
    git(tmp.path(), &["init", "-q", "-b", "master"]);
    git(tmp.path(), &["config", "user.email", "test@test.com"]);
    git(tmp.path(), &["config", "user.name", "Test"]);
    std::fs::write(tmp.path().join("README.md"), "base\n").expect("write base");
    git(tmp.path(), &["add", "README.md"]);
    git(tmp.path(), &["commit", "-m", "base"]);
    git(tmp.path(), &["checkout", "-q", "-b", "feature"]);

    std::fs::write(tmp.path().join("src.rs"), "fn main() {}\n").expect("write code");
    git(tmp.path(), &["add", "src.rs"]);
    git(tmp.path(), &["commit", "-m", "code only"]);

    let error = ensure_managed_spec_projections_in_pr(tmp.path(), "master")
        .expect_err("code PR must include managed spec projections");
    let message = error.to_string();
    assert!(message.contains("managed spec projections"), "{message}");
    assert!(
        message.contains("workspace_required") || message.contains("#1255"),
        "{message}"
    );
}

#[test]
fn container_launch_rejects_ambiguous_runtime_mount_paths() {
    for path in [
        "/repo:other",
        "/repo,other",
        "/repo\"other",
        "/repo\nother",
        "relative",
    ] {
        assert!(
            container_workspace_launch_command(
                Path::new(path),
                Path::new("/workspace"),
                "docker",
                "image",
                "test-invocation"
            )
            .unwrap_err()
            .to_string()
            .contains("CONTAINER_STORE_PATH_UNSUPPORTED")
        );
        assert!(
            container_workspace_launch_command(
                Path::new("/repo"),
                Path::new(path),
                "podman",
                "image",
                "test-invocation"
            )
            .is_err()
        );
    }
}

#[cfg(unix)]
#[test]
fn container_launch_rejects_non_utf8_paths() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/repo\xff"));
    assert!(
        container_workspace_launch_command(
            path,
            Path::new("/workspace"),
            "docker",
            "image",
            "test-invocation"
        )
        .is_err()
    );
}

#[cfg(unix)]
#[test]
fn container_launch_snapshot_lifecycle_is_repeatable_and_failure_safe() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir().expect("tempdir");
    let repo = tmp.path().join("repo 'quoted' $literal `literal` \\path");
    let workspace = repo.join(".decapod/workspaces/test");
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let log = tmp.path().join("snapshots");
    let args_log = tmp.path().join("runtime-args");
    for (name, script) in [
        (
            "decapod",
            r##"#!/bin/sh
set -eu
[ "$1 $2 $3 $4" = "data database backup --destination" ]
printf '%s\n' "$5" >> "$SNAPSHOT_LOG"
printf 'verified snapshot' > "$5"
exit "$BACKUP_EXIT"
"##,
        ),
        (
            "mock-runtime",
            r##"#!/bin/sh
set -eu
printf '%s\n' "$@" > "$ARGS_LOG"
while [ "$#" -gt 0 ]; do
  if [ "$1" = '--mount' ]; then
    shift
    snapshot=${1#type=bind,src=}
    snapshot=${snapshot%,dst=/tmp/decapod-store.db,readonly}
    [ "$(cat -- "$snapshot")" = 'verified snapshot' ]
  fi
  shift
done
if [ "$RUNTIME_EXIT" = 143 ]; then
  kill -TERM "$PPID"
  exit 0
fi
exit "$RUNTIME_EXIT"
"##,
        ),
    ] {
        let path = bin.join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let command = container_workspace_launch_command(
        &repo,
        &workspace,
        bin.join("mock-runtime").to_str().unwrap(),
        "test-image",
        "test-invocation",
    )
    .unwrap();
    let backups = workspace.join(".decapod/backups");
    std::fs::create_dir_all(&backups).unwrap();
    let unrelated = backups.join("existing.db");
    std::fs::write(&unrelated, "keep me").unwrap();
    for (backup_exit, runtime_exit, expected) in
        [(0, 0, 0), (0, 37, 37), (23, 0, 23), (0, 143, 143)]
    {
        if args_log.exists() {
            std::fs::remove_file(&args_log).unwrap();
        }
        let output = Command::new("sh")
            .args(["-c", &command])
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    bin.display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("SNAPSHOT_LOG", &log)
            .env("ARGS_LOG", &args_log)
            .env("BACKUP_EXIT", backup_exit.to_string())
            .env("RUNTIME_EXIT", runtime_exit.to_string())
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(std::fs::read_to_string(&unrelated).unwrap(), "keep me");
        assert_eq!(
            std::fs::read_dir(&backups).unwrap().count(),
            1,
            "only the unrelated snapshot remains"
        );
        if backup_exit != 0 {
            assert!(
                !args_log.exists(),
                "failed backup must prevent runtime execution"
            );
        } else {
            let args = std::fs::read_to_string(&args_log).unwrap();
            assert!(args.contains(&format!("-v\n{}:{}\n", repo.display(), repo.display())));
            assert!(args.contains(&format!(
                "--tmpfs\n{}/.decapod/data:rw,nosuid,nodev,mode=0700\n",
                repo.display()
            )));
            assert!(args.contains(",dst=/tmp/decapod-store.db,readonly\n"));
            assert!(args.starts_with("run\n--rm\n-it\n"));
            assert!(args.contains("-e\nDECAPOD_CONTAINER=1\n"));
            assert!(args.contains("--label\norg.decapod.managed=workspace\n"));
            assert!(args.contains(&format!(
                "--label\norg.decapod.workspace.path={}\n",
                workspace.display()
            )));
            assert!(args.contains("--label\norg.decapod.invocation=test-invocation\n"));
            assert!(args.contains("mkdir -p -m 700 "));
            assert!(args.contains("/workspace-leases && cp -- /tmp/decapod-store.db "));
            assert!(args.contains("cp -- /tmp/decapod-store.db "));
            assert!(args.contains("/decapod.db && exec bash"));
        }
    }
    let snapshots = std::fs::read_to_string(&log).unwrap();
    let paths: std::collections::HashSet<_> = snapshots.lines().collect();
    assert_eq!(paths.len(), 4, "every invocation owns a fresh snapshot");
    assert!(paths.iter().all(|path| !Path::new(path).exists()));
}

fn isolation_repo() -> tempfile::TempDir {
    let repo = tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "master"]);
    git(repo.path(), &["config", "user.email", "test@example.com"]);
    git(repo.path(), &["config", "user.name", "Isolation Test"]);
    std::fs::write(repo.path().join("tracked.txt"), "committed\n").unwrap();
    std::fs::write(
        repo.path().join(".gitignore"),
        "ignored/\n.decapod/data/\n.decapod/workspaces/\n",
    )
    .unwrap();
    std::fs::create_dir_all(repo.path().join(".decapod")).unwrap();
    std::fs::write(
        repo.path().join(".decapod/config.toml"),
        "[repo]\nbase_branch = \"master\"\n[workspace]\nmin_free_bytes = 0\n",
    )
    .unwrap();
    std::fs::write(
        repo.path().join(".decapod/governance.json"),
        "{\"schema_version\":\"1.0.0\"}\n",
    )
    .unwrap();
    git(repo.path(), &["add", "."]);
    git(repo.path(), &["commit", "-qm", "base"]);
    repo
}

#[test]
fn worktree_disk_floor_uses_the_committed_base_and_preserves_existing_worktrees() {
    let repo = isolation_repo();
    let root = repo.path();
    let config_path = root.join(".decapod/config.toml");
    let write_floor = |bytes| {
        let mut config = crate::cli::DecapodProjectConfig::default();
        config.workspace.min_free_bytes = Some(bytes);
        std::fs::write(&config_path, toml::to_string(&config).unwrap()).unwrap();
    };
    write_floor(1);
    git(root, &["add", ".decapod/config.toml"]);
    git(root, &["commit", "-qm", "Allow an existing worktree"]);
    let existing = create_worktree(root, "agent/existing", "test", "one", "master").unwrap();
    assert!(existing.0.join("tracked.txt").is_file());

    write_floor(i64::MAX as u64);
    git(root, &["add", ".decapod/config.toml"]);
    git(
        root,
        &[
            "commit",
            "-qm",
            "Accept a floor above the fixture filesystem",
        ],
    );
    write_floor(1);

    let reused = create_worktree(root, "agent/existing", "test", "one", "master").unwrap();
    assert_eq!(reused, (existing.0, None));
    let error = create_worktree(root, "agent/new", "test", "two", "master").unwrap_err();
    assert!(
        error.to_string().contains("WORKSPACE_DISK_SPACE_LOW"),
        "{error}"
    );
    assert!(!git_ref_exists(root, "refs/heads/agent/new"));
    assert!(!root.join(".decapod/workspaces/test-two-agent-new").exists());

    let error = require_worktree_disk_headroom(root, &root.join("missing"), "master").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("WORKSPACE_DISK_SPACE_UNAVAILABLE"),
        "{error}"
    );
    git(root, &["add", ".decapod/config.toml"]);
    git(
        root,
        &["commit", "-qm", "Accept a floor the fixture can meet"],
    );
    let new = create_worktree(root, "agent/new", "test", "two", "master").unwrap();
    assert!(new.0.join("tracked.txt").is_file());
}

#[test]
fn linked_worktree_admission_waits_for_the_current_allocation_and_preserves_reuse() {
    let repo = isolation_repo();
    let root = repo.path();
    let parent = root.join(".decapod/workspaces");
    crate::core::fs_permissions::ensure_private_dir(&parent).unwrap();

    let allocating = crate::core::workspace_lifecycle::acquire_admission_lease(root).unwrap();
    let error = create_worktree(root, "agent/concurrent", "test", "one", "master").unwrap_err();
    assert!(
        error.to_string().contains("WORKSPACE_ADMISSION_BUSY"),
        "{error}"
    );
    assert!(!git_ref_exists(root, "refs/heads/agent/concurrent"));
    assert!(!parent.join("test-one-agent-concurrent").exists());
    drop(allocating);

    let (path, base) = create_worktree(root, "agent/concurrent", "test", "one", "master").unwrap();
    assert!(base.is_some());
    assert_eq!(
        std::fs::read_to_string(path.join("tracked.txt")).unwrap(),
        "committed\n"
    );
    let allocating = crate::core::workspace_lifecycle::acquire_admission_lease(root).unwrap();
    let reused = create_worktree(root, "agent/concurrent", "test", "one", "master").unwrap();
    assert_eq!(reused, (path, None));
    drop(allocating);
}

#[test]
fn dirty_root_isolation_preserves_files_and_uses_only_committed_base() {
    use crate::core::dirty_classification::DirtyFileClass;
    let repo = isolation_repo();
    let root = repo.path();
    std::fs::write(root.join("tracked.txt"), "user staged changes\n").unwrap();
    git(root, &["add", "tracked.txt"]);
    std::fs::write(root.join("tracked.txt"), "user unstaged changes\n").unwrap();
    std::fs::write(root.join("untracked\n\"note.txt"), "private\n").unwrap();
    std::fs::create_dir_all(root.join("ignored")).unwrap();
    std::fs::write(root.join("ignored/private.txt"), "ignored private\n").unwrap();
    std::fs::write(
        root.join(".decapod/governance.json"),
        "{\"schema_version\":\"1.0.0\",\"baseline\":{\"policy\":{\"user\":true}}}\n",
    )
    .unwrap();
    let paths = [
        "tracked.txt",
        "untracked\n\"note.txt",
        "ignored/private.txt",
        ".decapod/governance.json",
        ".git/index",
    ];
    let before: Vec<_> = paths
        .iter()
        .map(|path| std::fs::read(root.join(path)).unwrap())
        .collect();
    let inventory = root_isolation(root).unwrap();
    assert!(
        inventory
            .files
            .iter()
            .any(|file| file.path == "ignored/" && file.status == "!!")
    );
    assert!(
        inventory
            .files
            .iter()
            .any(|file| file.path == "untracked\n\"note.txt" && file.status == "??")
    );
    assert!(
        inventory
            .files
            .iter()
            .any(|file| file.path == ".decapod/governance.json"
                && file.class == DirtyFileClass::GovernanceTracked)
    );
    assert_eq!(
        serde_json::to_value(&inventory).unwrap(),
        serde_json::to_value(root_isolation(root).unwrap()).unwrap()
    );
    let workspace = create_worktree(root, "agent/isolated-one", "test", "one", "master")
        .unwrap()
        .0;
    let second = create_worktree(root, "agent/isolated-two", "test", "two", "master")
        .unwrap()
        .0;
    assert_ne!(workspace, second);
    for path in [workspace, second] {
        assert_eq!(
            std::fs::read_to_string(path.join("tracked.txt")).unwrap(),
            "committed\n"
        );
        assert!(!path.join("untracked\n\"note.txt").exists());
        assert!(!path.join("ignored/private.txt").exists());
        assert_eq!(
            std::fs::read_to_string(path.join(".decapod/governance.json")).unwrap(),
            "{\"schema_version\":\"1.0.0\"}\n"
        );
    }
    for (path, expected) in paths.iter().zip(before) {
        assert_eq!(
            std::fs::read(root.join(path)).unwrap(),
            expected,
            "source changed: {path}"
        );
    }
}

#[test]
fn workspace_collision_preserves_unowned_target_and_existing_branch() {
    let repo = isolation_repo();
    let path = repo
        .path()
        .join(".decapod/workspaces/test-one-agent-collision");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join("user.txt"), "preserve").unwrap();
    let error =
        create_worktree(repo.path(), "agent/collision", "test", "one", "master").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("WORKSPACE_PATH_OWNERSHIP_CONFLICT")
    );
    assert!(
        error
            .to_string()
            .contains("existing_unowned_workspace_target")
    );
    assert_eq!(
        std::fs::read_to_string(path.join("user.txt")).unwrap(),
        "preserve"
    );
    git(repo.path(), &["branch", "agent/existing"]);
    let error =
        create_worktree(repo.path(), "agent/existing", "test", "two", "master").unwrap_err();
    assert!(error.to_string().contains("WORKSPACE_CREATE_FAILED"));
}

#[test]
fn workspace_requires_resolved_base_instead_of_implicit_head() {
    let repo = isolation_repo();
    let error = create_worktree(repo.path(), "agent/test", "test", "one", "missing").unwrap_err();
    assert!(error.to_string().contains("WORKSPACE_BASE_UNRESOLVED"));
}

#[cfg(unix)]
#[test]
fn workspace_symlink_parent_cannot_redirect_mutations() {
    let repo = isolation_repo();
    let outside = tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), repo.path().join(".decapod/workspaces")).unwrap();
    let error = create_worktree(repo.path(), "agent/test", "test", "one", "master").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("non_directory_or_symlink_parent")
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
fn generated_branch_scope_disambiguates_shared_task_hashes() {
    let primary = AssignedTodoRef {
        id: "bugs_01m4jdaambn944vm".into(),
        hash: "01m4jd".into(),
    };
    let other = AssignedTodoRef {
        id: "bugs_01m4jdgcqhcy5tse".into(),
        hash: "01m4jd".into(),
    };
    for selected in [vec![primary.clone()], vec![primary.clone(), other.clone()]] {
        let scope = build_generated_branch_scope(&selected);
        let branch = format!("agent/test/{scope}-1782239277");
        assert!(branch.contains(&primary.id));
        assert!(branch_contains_any_todo_id_or_hash(
            &branch,
            std::slice::from_ref(&primary)
        ));
        assert!(!branch_contains_any_todo_id_or_hash(
            &branch,
            std::slice::from_ref(&other)
        ));
    }
    // Preserve the old path component for explicitly named workspaces; callers
    // must still reject a genuinely ambiguous user-supplied hash-only branch.
    let compact = build_todo_scope_component(&[primary.clone(), other.clone()]);
    assert_eq!(compact, "todo-01m4jd-plus-1");
    for task in [primary, other] {
        assert!(branch_contains_any_todo_id_or_hash(
            &format!("agent/test/{compact}"),
            &[task]
        ));
    }
}

#[test]
fn full_task_ids_never_claim_another_task_with_same_short_hash() {
    let first = AssignedTodoRef {
        id: "bugs_01m4jdaambn944vm".into(),
        hash: "01m4jd".into(),
    };
    let second = AssignedTodoRef {
        id: "bugs_01m4jdgcqhcy5tse".into(),
        hash: "01m4jd".into(),
    };
    let branch = format!("agent/integration/{}", first.id);
    assert!(branch_contains_any_todo_id_or_hash(&branch, &[first]));
    assert!(!branch_contains_any_todo_id_or_hash(
        &branch,
        std::slice::from_ref(&second)
    ));
    assert!(branch_contains_any_todo_id_or_hash(
        "agent/test/todo-01m4jd",
        &[second]
    ));
}

#[test]
fn dirty_isolation_inventory_preserves_both_rename_paths() {
    let repo = isolation_repo();
    git(repo.path(), &["mv", "tracked.txt", "renamed\nfile.txt"]);
    let inventory = root_isolation(repo.path()).unwrap();
    assert!(
        inventory
            .files
            .iter()
            .any(|file| file.path == "tracked.txt" && file.status.contains('R'))
    );
    assert!(
        inventory
            .files
            .iter()
            .any(|file| file.path == "renamed\nfile.txt" && file.status.contains('R'))
    );
}

#[test]
fn container_profile_requires_verified_runtime_cleanup() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join(container::MANAGED_DOCKERFILE_REL_PATH);
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    std::fs::write(profile, "FROM scratch\n").unwrap();
    let result = reconcile_workspace_containers(
        temp.path(),
        Err(DecapodError::NotFound("runtime unavailable".into())),
    );
    assert!(
        result.is_err(),
        "container ownership must remain unresolved without runtime"
    );
}

#[test]
fn plain_git_workspace_does_not_require_installed_container_runtime() {
    let temp = tempdir().unwrap();
    assert!(
        reconcile_workspace_containers(
            temp.path(),
            Err(DecapodError::NotFound("runtime unavailable".into()))
        )
        .is_ok()
    );
}

#[test]
fn interrupted_owned_reservation_retry_preserves_new_user_files() {
    let temp = tempdir().unwrap();
    git(temp.path(), &["init", "-b", "master"]);
    git(temp.path(), &["config", "user.name", "Test"]);
    git(
        temp.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(temp.path().join("README"), "base").unwrap();
    git(temp.path(), &["add", "README"]);
    git(temp.path(), &["commit", "-m", "base"]);
    let target = temp
        .path()
        .join(".decapod/workspaces/tester-todo-safe-agent-test-retry");
    let owned = crate::core::workspace_lifecycle::reserve(temp.path(), &target, false).unwrap();
    drop(owned);
    std::fs::write(target.join("user-note"), "keep").unwrap();
    assert!(
        create_worktree(
            temp.path(),
            "agent/test/retry",
            "tester",
            "todo-safe",
            "master"
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(target.join("user-note")).unwrap(),
        "keep"
    );
}

#[test]
fn legacy_container_profile_never_trusts_another_engines_empty_inventory() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join(container::MANAGED_DOCKERFILE_REL_PATH);
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    std::fs::write(profile, "FROM scratch\n").unwrap();
    assert!(reconcile_workspace_containers(temp.path(), Ok("podman".into())).is_err());
    assert!(reconcile_workspace_containers(temp.path(), Ok("docker".into())).is_err());
    assert!(temp.path().exists());
}

#[test]
fn readiness_can_retry_failed_history_without_rewriting_it_or_ignoring_boundaries() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-q", "-b", "master"]);
    trajectory::init_trajectory(
        root,
        trajectory::TrajectoryInit {
            run_id: "retry-proof".into(),
            task_id: Some("bugs_123456".into()),
            intent_id: None,
            original_intent: "Repair failing code".into(),
            derived_intent: "Run fresh complete readiness before publication".into(),
            active_boundaries: vec![],
            repo_scope: vec![".".into()],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    trajectory::record_trajectory(
        root,
        "retry-proof",
        trajectory::TrajectoryUpdate {
            checks: vec![trajectory::TrajectoryCheck {
                name: "prior validation".into(),
                status: trajectory::TrajectoryCheckStatus::Failed,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    let before = std::fs::read(trajectory::trajectory_cookie_path(root)).unwrap();
    verify_trajectory_binding_for_readiness(root, "agent/test/bugs_123456").unwrap();
    verify_trajectory_binding_for_readiness(root, "agent/docs-bootstrap/bugs_123456").unwrap();
    assert!(verify_trajectory_gate_for_publish(root, "agent/test/bugs_123456").is_err());
    assert_eq!(
        before,
        std::fs::read(trajectory::trajectory_cookie_path(root)).unwrap()
    );
    assert_eq!(
        trajectory::load_trajectory_cookie(root)
            .unwrap()
            .unwrap()
            .proof_status,
        trajectory::TrajectoryProofStatus::Failed
    );
    assert!(verify_trajectory_binding_for_readiness(root, "agent/test/bugs_654321").is_err());
    assert!(
        verify_trajectory_binding_for_readiness(root, "agent/docs-bootstrap/bugs_654321").is_err()
    );
    trajectory::record_trajectory(
        root,
        "retry-proof",
        trajectory::TrajectoryUpdate {
            blockers: vec!["Human decision required".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let error =
        verify_trajectory_binding_for_readiness(root, "agent/test/bugs_123456").unwrap_err();
    assert!(error.to_string().contains("Human decision required"));
}

#[test]
fn scrub_ambient_git_overrides_strips_redirects_and_pins_zero_config_count() {
    let mut cmd = Command::new("git");
    scrub_ambient_git_overrides(&mut cmd);
    let envs: std::collections::BTreeMap<std::ffi::OsString, Option<std::ffi::OsString>> = cmd
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(std::ffi::OsStr::to_os_string)))
        .collect();

    assert_eq!(
        envs.get(std::ffi::OsStr::new("GIT_CONFIG_NOSYSTEM"))
            .and_then(|v| v.as_deref()),
        Some(std::ffi::OsStr::new("1"))
    );
    assert_eq!(
        envs.get(std::ffi::OsStr::new("GIT_CONFIG_GLOBAL"))
            .and_then(|v| v.as_deref()),
        Some(std::ffi::OsStr::new("/dev/null"))
    );
    assert_eq!(
        envs.get(std::ffi::OsStr::new("GIT_CONFIG_COUNT"))
            .and_then(|v| v.as_deref()),
        Some(std::ffi::OsStr::new("0"))
    );
    assert_eq!(
        envs.get(std::ffi::OsStr::new("GIT_GRAFT_FILE"))
            .and_then(|v| v.as_deref()),
        Some(std::ffi::OsStr::new("/dev/null"))
    );
    for removed in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_EXEC_PATH",
        "GIT_NAMESPACE",
        "GIT_REPLACE_REF_BASE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    ] {
        assert_eq!(
            envs.get(std::ffi::OsStr::new(removed)),
            Some(&None),
            "{removed} must be explicitly removed from child git environment"
        );
    }

    // Verify bare repository inspection works cleanly through the scrubbed helper
    // even when a caller supplies safe.bareRepository=explicit in its own shell.
    let bare_dir = tempdir().unwrap();
    git(bare_dir.path(), &["init", "--bare", "-q"]);
    assert!(is_bare_git_repository(bare_dir.path()));
}

#[test]
fn canonical_local_target_resolves_strictly_behind_origin_readonly_and_rejects_drift() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("root");
    let bare = dir.path().join("origin.git");
    let peer = dir.path().join("peer");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&bare).unwrap();

    let run_git = |cwd: &Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Canonical Local Target Test")
            .env("GIT_COMMITTER_NAME", "Canonical Local Target Test")
            .env("GIT_AUTHOR_EMAIL", "target-2682@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "target-2682@example.invalid")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };

    run_git(&bare, &["init", "--bare", "-q", "-b", "main"]);
    run_git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("README.md"), "base\n").unwrap();
    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-q", "-m", "initial base"]);
    let base_a = run_git(&root, &["rev-parse", "refs/heads/main"]);

    let git_bin = crate::readiness_installed_tool(&root, "git").unwrap();

    // 1. Pure local repo (no origin/main tracking ref): resolves to refs/heads/main.
    let pure_local = resolve_canonical_local_target_oid(&root, &git_bin, "main").unwrap();
    assert_eq!(pure_local.oid, base_a);
    assert_eq!(pure_local.authoritative_ref, "refs/heads/main");
    assert_eq!(pure_local.remote_tracking_oid, None);
    assert!(!pure_local.local_strictly_behind_origin);

    // 2. Synchronized repo (local == origin/main): resolves to refs/heads/main.
    run_git(&root, &["remote", "add", "origin", bare.to_str().unwrap()]);
    run_git(&root, &["push", "-q", "-u", "origin", "main"]);
    let synced = resolve_canonical_local_target_oid(&root, &git_bin, "main").unwrap();
    assert_eq!(synced.oid, base_a);
    assert_eq!(synced.authoritative_ref, "refs/heads/main");
    assert_eq!(synced.remote_tracking_oid.as_deref(), Some(base_a.as_str()));
    assert!(!synced.local_strictly_behind_origin);

    // 3. Strictly behind (origin/main advances via merged PR, fetched into root without
    //    mutating refs/heads/main — INV-ROOT-ISOLATION): resolves read-only to origin/main.
    run_git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            peer.to_str().unwrap(),
        ],
    );
    std::fs::write(peer.join("merged.txt"), "merged PR commit\n").unwrap();
    run_git(&peer, &["add", "-A"]);
    run_git(&peer, &["commit", "-q", "-m", "merged PR on origin/main"]);
    run_git(&peer, &["push", "-q", "origin", "main"]);
    let origin_b = run_git(&peer, &["rev-parse", "refs/heads/main"]);
    assert_ne!(base_a, origin_b);

    run_git(&root, &["fetch", "-q", "origin", "main"]);
    assert_eq!(
        run_git(&root, &["rev-parse", "refs/heads/main"]),
        base_a,
        "precondition: root refs/heads/main stays untouched"
    );

    let strictly_behind = resolve_canonical_local_target_oid(&root, &git_bin, "main").unwrap();
    assert_eq!(strictly_behind.oid, origin_b);
    assert_eq!(
        strictly_behind.authoritative_ref,
        "refs/remotes/origin/main"
    );
    assert_eq!(strictly_behind.local_oid, base_a);
    assert_eq!(
        strictly_behind.remote_tracking_oid.as_deref(),
        Some(origin_b.as_str())
    );
    assert!(strictly_behind.local_strictly_behind_origin);
    // INV-ROOT-ISOLATION: read-only resolution MUST NOT mutate local refs/heads/main.
    assert_eq!(
        run_git(&root, &["rev-parse", "refs/heads/main"]),
        base_a,
        "resolve_canonical_local_target_oid must never mutate refs/heads/main"
    );

    // 4. Diverged (local main gets an independent commit off base_a while origin/main is at origin_b):
    //    MUST fail closed with STALE_ACCEPTED_BASE + LOCAL_TARGET_DRIFT (diverged).
    std::fs::write(
        root.join("local-diverged.txt"),
        "independent local commit\n",
    )
    .unwrap();
    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-q", "-m", "diverged local main"]);
    let local_diverged = run_git(&root, &["rev-parse", "refs/heads/main"]);
    let diverged_err = resolve_canonical_local_target_oid(&root, &git_bin, "main")
        .unwrap_err()
        .to_string();
    assert!(
        diverged_err.contains("STALE_ACCEPTED_BASE"),
        "{diverged_err}"
    );
    assert!(
        diverged_err.contains("LOCAL_TARGET_DRIFT"),
        "{diverged_err}"
    );
    assert!(diverged_err.contains("diverged"), "{diverged_err}");
    assert!(diverged_err.contains(&local_diverged), "{diverged_err}");
    assert!(diverged_err.contains(&origin_b), "{diverged_err}");

    // 5. Local strictly ahead of origin/main (origin_b is ancestor of local_ahead):
    //    MUST also fail closed with STALE_ACCEPTED_BASE + LOCAL_TARGET_DRIFT (local_ahead_of_origin).
    run_git(&root, &["reset", "--hard", "-q", &origin_b]);
    std::fs::write(root.join("local-ahead.txt"), "unpushed local commit\n").unwrap();
    run_git(&root, &["add", "-A"]);
    run_git(&root, &["commit", "-q", "-m", "local ahead of origin"]);
    let local_ahead = run_git(&root, &["rev-parse", "refs/heads/main"]);
    let ahead_err = resolve_canonical_local_target_oid(&root, &git_bin, "main")
        .unwrap_err()
        .to_string();
    assert!(ahead_err.contains("STALE_ACCEPTED_BASE"), "{ahead_err}");
    assert!(ahead_err.contains("LOCAL_TARGET_DRIFT"), "{ahead_err}");
    assert!(ahead_err.contains("local_ahead_of_origin"), "{ahead_err}");
    assert!(ahead_err.contains(&local_ahead), "{ahead_err}");
    assert!(ahead_err.contains(&origin_b), "{ahead_err}");
}

#[test]
fn observe_checkout_timeout_clamping_and_container_default_2908() {
    // Native host default = 15s; container / VirtioFS / elevated load default = 45s.
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(None, false),
        std::time::Duration::from_secs(DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(None, true),
        std::time::Duration::from_secs(CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );
    assert_eq!(DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS, 15);
    assert_eq!(CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS, 45);

    // Zero, empty, negative, or non-numeric values NEVER disable the bound (INV-BOUNDED-VALIDATE).
    for invalid in ["", "0", "-5", "unlimited", "nan"] {
        assert_eq!(
            resolve_observe_checkout_timeout_from_raw(Some(invalid), false),
            std::time::Duration::from_secs(DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS),
            "invalid raw '{invalid}' must fall back to native bounded default"
        );
        assert_eq!(
            resolve_observe_checkout_timeout_from_raw(Some(invalid), true),
            std::time::Duration::from_secs(CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS),
            "invalid raw '{invalid}' must fall back to container bounded default"
        );
    }

    // Values below minimum clamp strictly up to 15s.
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(Some("1"), false),
        std::time::Duration::from_secs(MIN_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(Some("14"), true),
        std::time::Duration::from_secs(MIN_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );

    // Values above ceiling clamp strictly down to 180s.
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(Some("181"), false),
        std::time::Duration::from_secs(MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(Some("99999"), true),
        std::time::Duration::from_secs(MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS)
    );

    // In-range explicit value is honored verbatim.
    assert_eq!(
        resolve_observe_checkout_timeout_from_raw(Some("75"), false),
        std::time::Duration::from_secs(75)
    );
}

#[cfg(unix)]
#[test]
fn observe_checkout_worktree_list_timeout_emits_timeout_under_load_and_prune_hint_fail_closed_2908()
{
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().unwrap();
    let main = dir.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    git(
        &main,
        &[
            "-c",
            "user.email=test-2908@example.invalid",
            "-c",
            "user.name=Observe Checkout 2908",
            "commit",
            "--allow-empty",
            "-qm",
            "root",
        ],
    );
    let linked = dir.path().join("linked-wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat/wt-a",
            linked.to_str().unwrap(),
        ],
    );

    // Fake git binary that stalls specifically on `worktree list` to simulate VirtioFS contention.
    let slow_git = dir.path().join("slow-worktree-git.sh");
    std::fs::write(
        &slow_git,
        "#!/bin/sh\nfor arg in \"$@\"; do\n  if [ \"$arg\" = \"worktree\" ]; then\n    sleep 2\n    exit 0\n  fi\ndone\nexec /usr/bin/git \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&slow_git, std::fs::Permissions::from_mode(0o755)).unwrap();

    // 1. Direct `listed_worktrees_with_git` timeout fails closed with TIMEOUT_UNDER_LOAD + prune-merged hint.
    let list_err =
        listed_worktrees_with_git(&slow_git, &main, std::time::Duration::from_millis(120))
            .unwrap_err()
            .to_string();
    assert!(
        list_err.contains(OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER),
        "expected TIMEOUT_UNDER_LOAD: {list_err}"
    );
    assert!(
        list_err.contains("decapod workspace prune-merged"),
        "expected actionable prune-merged hint: {list_err}"
    );
    assert!(
        list_err.contains(OBSERVE_CHECKOUT_TIMEOUT_ENV),
        "expected timeout env var in diagnostic: {list_err}"
    );

    // 2. `observe_checkout_with_git` timeout NEVER passes as a verified checkout;
    //    it fails closed with distinct TIMEOUT_UNDER_LOAD + prune-merged hint.
    let timeout =
        observe_checkout_with_git(&slow_git, &linked, std::time::Duration::from_millis(120))
            .expect_err(
                "timed-out worktree list MUST fail closed, never pass as verified checkout",
            );
    assert!(timeout.is_worktree_list);
    let err_msg = timeout
        .to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED")
        .to_string();
    assert!(
        err_msg.contains("AUTHORING_CHECKOUT_UNVERIFIED"),
        "{err_msg}"
    );
    assert!(
        err_msg.contains(OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER),
        "{err_msg}"
    );
    assert!(
        err_msg.contains("decapod workspace prune-merged"),
        "{err_msg}"
    );
    assert!(
        !err_msg.contains("AUTHORING_CHECKOUT_CHANGED"),
        "timeout must not be misreported as AUTHORING_CHECKOUT_CHANGED: {err_msg}"
    );

    // 3. Negative control: genuine non-Git / unregistered directory returns registered=false
    //    (Ok, NOT TIMEOUT_UNDER_LOAD).
    let non_git = dir.path().join("not-a-repo");
    std::fs::create_dir_all(&non_git).unwrap();
    let unregistered = observe_checkout_with_git(
        Path::new("git"),
        &non_git,
        std::time::Duration::from_secs(15),
    )
    .expect("non-git directory should not fail as TIMEOUT_UNDER_LOAD");
    assert!(!unregistered.registered);

    // 4. Negative control: actual checkout drift (switching branch on the worktree)
    //    still produces a distinct CheckoutIdentity != observed (triggering AUTHORING_CHECKOUT_CHANGED
    //    with zero TIMEOUT_UNDER_LOAD).
    let before = observe_checkout_with_git(
        Path::new("git"),
        &linked,
        std::time::Duration::from_secs(15),
    )
    .expect("healthy checkout observation must succeed");
    assert!(before.registered);
    assert_eq!(before.branch, "feat/wt-a");

    git(&linked, &["checkout", "-q", "-b", "feat/wt-b"]);
    let after = observe_checkout_with_git(
        Path::new("git"),
        &linked,
        std::time::Duration::from_secs(15),
    )
    .expect("healthy re-observation after branch drift must succeed");
    assert!(after.registered);
    assert_eq!(after.branch, "feat/wt-b");
    assert_ne!(
        before, after,
        "actual branch mutation must produce a distinct CheckoutIdentity for AUTHORING_CHECKOUT_CHANGED"
    );
}

#[test]
fn verify_provider_publication_material_includes_rev_parse_hint_2947() {
    let dir = tempdir().unwrap();
    let err = verify_provider_publication_material(dir.path(), "origin/master", "HEAD", "master")
        .expect_err("symbolic refs must still fail PUBLICATION_MATERIAL_BINDING_REQUIRED")
        .to_string();
    assert!(
        err.contains(
            "PUBLICATION_MATERIAL_BINDING_REQUIRED: use immutable base/head commit IDs and the declared target branch"
        ),
        "{err}"
    );
    assert!(
        err.contains("--base-branch $(git rev-parse origin/master)"),
        "expected rev-parse base hint: {err}"
    );
    assert!(
        err.contains("--head-ref $(git rev-parse HEAD)"),
        "expected rev-parse head hint: {err}"
    );
    assert!(
        err.contains("--target-base master --publication-material"),
        "expected target-base hint: {err}"
    );
}
