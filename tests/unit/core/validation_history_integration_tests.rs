use super::*;

fn git(root: &Path, arguments: &[&str]) -> String {
    let mut command = Command::new("git");
    command.current_dir(root).args(arguments);
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
    ] {
        command.env_remove(name);
    }
    let output = command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Historical proof test")
        .env("GIT_AUTHOR_EMAIL", "historical-proof@example.invalid")
        .env("GIT_COMMITTER_NAME", "Historical proof test")
        .env("GIT_COMMITTER_EMAIL", "historical-proof@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn source_tree(root: &Path, content: &str) -> String {
    std::fs::write(root.join("subject.txt"), content).unwrap();
    git(root, &["add", "--", "subject.txt"]);
    git(root, &["write-tree"])
}

fn commit(root: &Path, tree: &str, parents: &[&str], message: &str) -> String {
    let mut arguments = vec!["commit-tree", tree, "-m", message];
    for parent in parents {
        arguments.extend(["-p", *parent]);
    }
    git(root, &arguments)
}

fn fixture() -> (tempfile::TempDir, MaterialIdentity) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch=master"]);
    git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );
    let baseline = source_tree(root, "accepted baseline\n");
    let base = commit(root, &baseline, &[], "accepted baseline");
    git(root, &["update-ref", "refs/heads/master", &base]);
    let candidate_tree = source_tree(root, "validated candidate\n");
    let candidate = commit(root, &candidate_tree, &[&base], "original candidate");
    git(root, &["update-ref", "refs/heads/candidate", &candidate]);

    let mut material = test_fixture::record().proof.material;
    material.head_revision = candidate;
    material.accepted_base_revision = base;
    (dir, material)
}

#[test]
fn accepted_fast_forward_descendant_and_merge_bind_the_original_candidate() {
    let (dir, material) = fixture();
    let root = dir.path();
    let candidate = &material.head_revision;
    let candidate_tree = tree(root, candidate).unwrap();
    let descendant = commit(root, &candidate_tree, &[candidate], "later accepted commit");
    let merge = commit(
        root,
        &candidate_tree,
        &[&material.accepted_base_revision, candidate],
        "accepted merge",
    );
    for accepted in [candidate.as_str(), descendant.as_str(), merge.as_str()] {
        let witness = integration_for_target(root, &material, accepted).unwrap();
        assert_eq!(witness.mode, "ancestor");
        assert_eq!(witness.candidate_sha, *candidate);
        assert_eq!(witness.integration_sha, *candidate);
        assert_eq!(witness.accepted_sha, accepted);
        assert_eq!(witness.accepted_base, material.accepted_base_revision);
        witness.recheck_local(root).unwrap();
    }
}

#[test]
fn exact_tree_squash_and_rebase_keep_candidate_and_integration_identities_distinct() {
    let (dir, material) = fixture();
    let root = dir.path();
    let candidate_tree = tree(root, &material.head_revision).unwrap();
    let base_tree = tree(root, &material.accepted_base_revision).unwrap();
    let updated_base = commit(
        root,
        &base_tree,
        &[&material.accepted_base_revision],
        "accepted history advanced without material changes",
    );
    for (parent, message) in [
        (
            material.accepted_base_revision.as_str(),
            "squashed candidate",
        ),
        (updated_base.as_str(), "rebased candidate"),
    ] {
        let integrated = commit(root, &candidate_tree, &[parent], message);
        assert_ne!(integrated, material.head_revision);
        assert!(!ancestor(root, &material.head_revision, &integrated).unwrap());
        let later_tree = source_tree(root, "subsequent accepted work\n");
        let accepted = commit(root, &later_tree, &[&integrated], "later accepted work");
        let witness = integration_for_target(root, &material, &accepted).unwrap();
        assert_eq!(witness.mode, "equivalent_tree");
        assert_eq!(witness.candidate_sha, material.head_revision);
        assert_eq!(witness.integration_sha, integrated);
        assert_eq!(witness.accepted_sha, accepted);
        assert_ne!(witness.candidate_sha, witness.integration_sha);
        witness.recheck_local(root).unwrap();
    }
}

#[test]
fn matching_changed_file_or_patch_is_insufficient_without_the_complete_candidate_tree() {
    let (dir, material) = fixture();
    let root = dir.path();
    source_tree(root, "validated candidate\n");
    std::fs::write(
        root.join("unvalidated.txt"),
        "different accepted material\n",
    )
    .unwrap();
    git(root, &["add", "--", "unvalidated.txt"]);
    let changed_tree = git(root, &["write-tree"]);
    let accepted = commit(
        root,
        &changed_tree,
        &[&material.accepted_base_revision],
        "same task patch combined with different material",
    );
    assert_ne!(changed_tree, tree(root, &material.head_revision).unwrap());
    assert!(integration_for_target(root, &material, &accepted).is_err());
}

#[test]
fn an_identical_tree_on_unrelated_history_does_not_prove_accepted_integration() {
    let (dir, material) = fixture();
    let root = dir.path();
    let candidate_tree = tree(root, &material.head_revision).unwrap();
    let unrelated = commit(
        root,
        &candidate_tree,
        &[],
        "unrelated root with identical files",
    );
    assert_eq!(tree(root, &unrelated).unwrap(), candidate_tree);
    assert!(integration_for_target(root, &material, &unrelated).is_err());
    assert!(integration_for_target(root, &material, &material.accepted_base_revision).is_err());
}

#[test]
fn a_matching_tree_before_the_validated_base_is_not_a_new_integration() {
    let (dir, mut material) = fixture();
    let root = dir.path();
    let candidate_tree = tree(root, &material.head_revision).unwrap();
    let earlier_match = commit(
        root,
        &candidate_tree,
        &[&material.accepted_base_revision],
        "old accepted tree that resembles this candidate",
    );
    let newer_tree = source_tree(root, "new accepted baseline\n");
    let newer_base = commit(
        root,
        &newer_tree,
        &[&earlier_match],
        "new accepted baseline",
    );
    material.accepted_base_revision = newer_base.clone();
    material.head_revision = commit(root, &candidate_tree, &[&newer_base], "new candidate");
    let accepted = commit(
        root,
        &newer_tree,
        &[&newer_base],
        "accepted unrelated history",
    );
    assert!(ancestor(root, &earlier_match, &accepted).unwrap());
    assert!(integration_for_target(root, &material, &accepted).is_err());
}

#[test]
fn witness_recheck_rejects_substituted_identity_history_and_mode() {
    let (dir, material) = fixture();
    let root = dir.path();
    let original = integration_for_target(root, &material, &material.head_revision).unwrap();
    let orphan_tree = source_tree(root, "unrelated history\n");
    let orphan = commit(root, &orphan_tree, &[], "unrelated root");
    let mut invalid_witnesses = Vec::new();
    let mut witness = original.clone();
    witness.candidate_sha = material.accepted_base_revision.clone();
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.integration_sha = material.accepted_base_revision.clone();
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.accepted_sha = material.accepted_base_revision.clone();
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.accepted_base = orphan;
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.repository = "AnotherOwner/another-repository".into();
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.mode = "merged_pr_label".into();
    invalid_witnesses.push(witness);
    let mut witness = original.clone();
    witness.integration_sha = "HEAD".into();
    invalid_witnesses.push(witness);
    let mut witness = original;
    witness.accepted_sha = "f".repeat(40);
    invalid_witnesses.push(witness);
    for witness in invalid_witnesses {
        assert!(witness.recheck_local(root).is_err(), "{witness:?}");
    }
}

#[test]
fn replacement_refs_cannot_forge_candidate_ancestry() {
    let (dir, material) = fixture();
    let root = dir.path();
    let different_tree = source_tree(root, "accepted work without candidate\n");
    let accepted = commit(
        root,
        &different_tree,
        &[&material.accepted_base_revision],
        "real accepted history",
    );
    let fake_parentage = commit(
        root,
        &different_tree,
        &[&material.head_revision],
        "replacement claims original candidate as parent",
    );
    git(root, &["replace", &accepted, &fake_parentage]);
    // Ordinary Git observes the attacker-controlled replacement graph.
    git(
        root,
        &[
            "merge-base",
            "--is-ancestor",
            &material.head_revision,
            &accepted,
        ],
    );
    // Historical proof must inspect the actual commit objects instead.
    assert!(!ancestor(root, &material.head_revision, &accepted).unwrap());
    assert!(integration_for_target(root, &material, &accepted).is_err());
}

#[test]
fn physical_history_overrides_are_rejected_in_regular_and_linked_worktrees() {
    let (dir, material) = fixture();
    let root = dir.path();
    let witness = integration_for_target(root, &material, &material.head_revision).unwrap();
    let linked_parent = tempfile::tempdir().unwrap();
    let linked = linked_parent.path().join("linked");
    git(
        root,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().unwrap(),
            &material.head_revision,
        ],
    );
    witness.recheck_local(&linked).unwrap();
    let alternate = tempfile::tempdir().unwrap();
    for (name, content) in [
        ("info/grafts", format!("{}\n", material.head_revision)),
        (
            "objects/info/alternates",
            format!("{}\n", alternate.path().display()),
        ),
    ] {
        let path = root.join(".git").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        for checkout in [root, linked.as_path()] {
            // The reader still ignores graft-based parent rewriting, while
            // the admission guard rejects the physical mutable metadata.
            assert!(
                ancestor(
                    checkout,
                    &material.accepted_base_revision,
                    &material.head_revision
                )
                .unwrap()
            );
            let error =
                integration_for_target(checkout, &material, &material.head_revision).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("Git grafts or alternate object stores")
            );
            assert!(witness.recheck_local(checkout).is_err());
        }
        std::fs::remove_file(path).unwrap();
        witness.recheck_local(root).unwrap();
        witness.recheck_local(&linked).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn dangling_history_metadata_symlinks_are_rejected() {
    let (dir, material) = fixture();
    let root = dir.path();
    integration_for_target(root, &material, &material.head_revision).unwrap();
    for name in ["info/grafts", "objects/info/alternates"] {
        let path = root.join(".git").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(root.join("missing-metadata"), &path).unwrap();
        assert!(!path.exists());
        let error = reject_history_overrides(root).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Git grafts or alternate object stores")
        );
        std::fs::remove_file(path).unwrap();
    }
    integration_for_target(root, &material, &material.head_revision).unwrap();
}

#[cfg(unix)]
#[test]
fn physical_metadata_checks_preserve_trailing_directory_whitespace() {
    let (dir, material) = fixture();
    let root = dir.path();
    let metadata_parent = tempfile::tempdir().unwrap();
    let common_dir = metadata_parent.path().join("metadata ");
    git(
        root,
        &[
            "init",
            "--quiet",
            "--separate-git-dir",
            common_dir.to_str().unwrap(),
        ],
    );
    integration_for_target(root, &material, &material.head_revision).unwrap();
    for name in ["info/grafts", "objects/info/alternates"] {
        let path = common_dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        let error = reject_history_overrides(root).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Git grafts or alternate object stores")
        );
        std::fs::remove_file(path).unwrap();
    }
    integration_for_target(root, &material, &material.head_revision).unwrap();
}

#[test]
fn replay_uses_original_git_objects_after_branch_removal_and_later_checkout() {
    let (dir, material) = fixture();
    let root = dir.path();
    let candidate_tree = tree(root, &material.head_revision).unwrap();
    let integrated = commit(
        root,
        &candidate_tree,
        &[&material.accepted_base_revision],
        "accepted squash",
    );
    let later_tree = source_tree(root, "later accepted material\n");
    let accepted = commit(root, &later_tree, &[&integrated], "accepted after squash");
    let witness = integration_for_target(root, &material, &accepted).unwrap();
    git(root, &["update-ref", "-d", "refs/heads/candidate"]);
    git(
        root,
        &["checkout", "--quiet", "--force", "--detach", &accepted],
    );
    std::fs::write(
        root.join("subject.txt"),
        "unrelated current worktree edits\n",
    )
    .unwrap();
    let before = git(root, &["status", "--porcelain=v1"]);
    let current_head = git(root, &["rev-parse", "HEAD"]);
    for _ in 0..3 {
        witness.recheck_local(root).unwrap();
    }
    assert_eq!(git(root, &["status", "--porcelain=v1"]), before);
    assert_eq!(git(root, &["rev-parse", "HEAD"]), current_head);
    assert_ne!(current_head, material.head_revision);
}

#[test]
fn repeated_commit_validation_is_unambiguous_only_for_the_same_task_contract() {
    let (dir, material) = fixture();
    let root = dir.path();
    let store = Store {
        kind: super::super::store::StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    std::fs::create_dir_all(&store.root).unwrap();
    std::fs::write(
        root.join(".decapod/config.toml"),
        toml::to_string(&crate::cli::DecapodProjectConfig::default()).unwrap(),
    )
    .unwrap();
    let conn = Connection::open(events::canonical_db_path(&store.root)).unwrap();
    let seed = test_fixture::record();
    let original = test_fixture::persist(
        &conn,
        &store.root,
        material.clone(),
        seed.task_binding.clone(),
        seed.validation_epoch.clone(),
    )
    .unwrap();
    let repeated = test_fixture::persist(
        &conn,
        &store.root,
        material.clone(),
        seed.task_binding.clone(),
        seed.validation_epoch.clone(),
    )
    .unwrap();
    assert_ne!(original.record_id(), repeated.record_id());
    assert_eq!(
        lookup(root, &store, &material.head_revision)
            .unwrap()
            .record_id(),
        repeated.record_id()
    );
    assert_eq!(
        lookup_record(root, &store, &material.head_revision, original.record_id())
            .unwrap()
            .record_digest(),
        original.record_digest()
    );

    let mut changed_task = seed.task_binding;
    changed_task.contract_digest = digest(&"different task obligations").unwrap();
    test_fixture::persist(
        &conn,
        &store.root,
        material.clone(),
        changed_task,
        seed.validation_epoch,
    )
    .unwrap();
    assert!(lookup(root, &store, &material.head_revision).is_err());
    // Exact replay never silently switches to a later invocation or contract.
    assert_eq!(
        lookup_record(root, &store, &material.head_revision, original.record_id())
            .unwrap()
            .record_digest(),
        original.record_digest()
    );

    conn.execute(
        "UPDATE events SET payload='{}' WHERE stream=?1 AND event_id=?2",
        db::params![events::VERIFICATION, original.record_id()],
    )
    .unwrap();
    assert!(lookup(root, &store, &material.head_revision).is_err());
    assert!(lookup_record(root, &store, &material.head_revision, original.record_id()).is_err());
    assert_eq!(
        lookup_record(root, &store, &material.head_revision, repeated.record_id())
            .unwrap()
            .record_digest(),
        repeated.record_digest()
    );
}

struct MockGhRunner {
    exit_code: i32,
    stdout: Vec<u8>,
    captured_paths: Vec<String>,
}

impl crate::core::snapshot_provider::Runner for MockGhRunner {
    fn execute(
        &mut self,
        command: &crate::core::snapshot_provider::CommandSpec,
        _budget: &crate::core::snapshot_provider::Budget<'_>,
    ) -> std::io::Result<crate::core::snapshot_provider::Reply> {
        if let Some(crate::core::snapshot_provider::ProviderRequest::GithubGet { path }) =
            command.provider_request()
        {
            self.captured_paths.push(path.clone());
        }
        Ok(crate::core::snapshot_provider::Reply {
            exit_code: self.exit_code,
            stdout: self.stdout.clone(),
        })
    }
}

#[test]
fn github_ref_api_endpoint_encodes_nested_branches_and_rejects_invalid_inputs() {
    assert_eq!(
        github_ref_api_endpoint("DecapodLabs", "private-repo", "refs/heads/master").unwrap(),
        "repos/DecapodLabs/private-repo/git/ref/heads/master"
    );
    assert_eq!(
        github_ref_api_endpoint("DecapodLabs", "private-repo", "refs/heads/release/v1.0").unwrap(),
        "repos/DecapodLabs/private-repo/git/ref/heads/release/v1.0"
    );
    assert!(github_ref_api_endpoint("DecapodLabs", "private-repo", "master").is_err());
    assert!(github_ref_api_endpoint("../bad", "repo", "refs/heads/master").is_err());
}

#[test]
fn private_repo_accepted_target_uses_authenticated_gh_runner_and_rejects_bad_replies() {
    let (dir, material) = fixture();
    let root = dir.path();
    let accepted = material.head_revision.clone();
    let body = serde_json::json!({
        "ref": "refs/heads/master",
        "object": {
            "sha": accepted,
            "type": "commit"
        }
    });
    let mut runner = MockGhRunner {
        exit_code: 0,
        stdout: serde_json::to_vec(&body).unwrap(),
        captured_paths: Vec::new(),
    };
    let line = accepted_target_via_gh_runner(
        &mut runner,
        root,
        "DecapodLabs",
        "decapod",
        "refs/heads/master",
    )
    .unwrap();
    assert_eq!(line, format!("{accepted}\trefs/heads/master"));
    assert_eq!(
        runner.captured_paths,
        vec!["repos/DecapodLabs/decapod/git/ref/heads/master"]
    );
    let witness = integration_for_target(root, &material, &accepted).unwrap();
    witness.recheck_local(root).unwrap();

    for bad in [
        serde_json::json!({"ref": "refs/heads/other", "object": {"sha": accepted, "type": "commit"}}),
        serde_json::json!({"ref": "refs/heads/master", "object": {"sha": accepted, "type": "tag"}}),
        serde_json::json!({"ref": "refs/heads/master", "object": {"sha": "not-a-sha", "type": "commit"}}),
    ] {
        let mut runner = MockGhRunner {
            exit_code: 0,
            stdout: serde_json::to_vec(&bad).unwrap(),
            captured_paths: Vec::new(),
        };
        assert!(
            accepted_target_via_gh_runner(
                &mut runner,
                root,
                "DecapodLabs",
                "decapod",
                "refs/heads/master",
            )
            .is_err()
        );
    }
    let mut failing_runner = MockGhRunner {
        exit_code: 1,
        stdout: b"{\"message\":\"Bad credentials\"}".to_vec(),
        captured_paths: Vec::new(),
    };
    assert!(
        accepted_target_via_gh_runner(
            &mut failing_runner,
            root,
            "DecapodLabs",
            "decapod",
            "refs/heads/master",
        )
        .is_err()
    );
}

#[test]
fn authenticated_private_repo_transport_redacts_errors_when_unavailable() {
    let (dir, _) = fixture();
    let root = dir.path();
    let store_root = root.join(".decapod/data");
    std::fs::create_dir_all(&store_root).unwrap();
    let missing_bin = root.join("nonexistent-git");
    let repo = workspace::ReadinessRepository {
        canonical_name: "DecapodLabs/private-test".into(),
        owner: "DecapodLabs".into(),
        repository: "private-test".into(),
        forge: Some("github".into()),
        delivery_tier: workspace::DeliveryTier::ForgeAdmitted,
        remote_url: "https://github.com/DecapodLabs/private-test.git".into(),
        local_target_root: None,
    };
    let err =
        accepted_target_for_repository(root, &store_root, &missing_bin, &repo, "refs/heads/master")
            .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("isolated host-user authenticated transport"));
    assert!(!msg.contains("ghp_"));
    assert!(!msg.contains("github_pat_"));
}

#[test]
fn canonical_local_target_post_merge_integration_uses_strictly_ahead_origin_readonly_and_rejects_diverged()
 {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );

    // 1. Seed older local refs/heads/main at A (kept untouched to enforce INV-ROOT-ISOLATION).
    let tree_a = source_tree(&root, "older root main\n");
    let commit_a = commit(&root, &tree_a, &[], "older root main");
    git(&root, &["update-ref", "refs/heads/main", &commit_a]);

    // 2. Fetched origin/main is strictly ahead at B (accepted base for candidate).
    let tree_b = source_tree(&root, "fetched origin base\n");
    let commit_b = commit(&root, &tree_b, &[&commit_a], "fetched origin base");

    // 3. Candidate C builds on B, then PR merges C into origin/main at M.
    let tree_c = source_tree(&root, "validated candidate payload\n");
    let commit_c = commit(&root, &tree_c, &[&commit_b], "validated candidate");
    let commit_m = commit(
        &root,
        &tree_c,
        &[&commit_b, &commit_c],
        "merged PR on origin/main",
    );
    git(
        &root,
        &["update-ref", "refs/remotes/origin/main", &commit_m],
    );

    let git_bin = crate::readiness_installed_tool(&root, "git").unwrap();

    // Post-merge resolution: local refs/heads/main (A) is strictly behind origin/main (M).
    let resolved = workspace::resolve_canonical_local_target_oid(&root, &git_bin, "main").unwrap();
    assert_eq!(resolved.oid, commit_m);
    assert!(resolved.local_strictly_behind_origin);
    // INV-ROOT-ISOLATION: refs/heads/main MUST remain untouched at A.
    assert_eq!(git(&root, &["rev-parse", "refs/heads/main"]), commit_a);

    let mut material = test_fixture::record().proof.material;
    material.base_branch = "main".into();
    material.accepted_base_revision = commit_b.clone();
    material.head_revision = commit_c.clone();

    let witness = integration_for_target(&root, &material, &resolved.oid).unwrap();
    assert_eq!(witness.mode, "ancestor");
    assert_eq!(witness.candidate_sha, commit_c);
    assert_eq!(witness.accepted_sha, commit_m);
    assert_eq!(witness.accepted_base, commit_b);
    witness.recheck_local(&root).unwrap();

    // Adversarial control: diverge local refs/heads/main off A onto D (neither ancestor of M).
    let tree_d = source_tree(&root, "diverged local main\n");
    let commit_d = commit(&root, &tree_d, &[&commit_a], "diverged local main");
    git(&root, &["update-ref", "refs/heads/main", &commit_d]);
    let drift_err = workspace::resolve_canonical_local_target_oid(&root, &git_bin, "main")
        .unwrap_err()
        .to_string();
    assert!(drift_err.contains("STALE_ACCEPTED_BASE"), "{drift_err}");
    assert!(drift_err.contains("LOCAL_TARGET_DRIFT"), "{drift_err}");
    assert!(drift_err.contains("diverged"), "{drift_err}");
}
