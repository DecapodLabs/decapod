//! Comprehensive end-to-end tests and physical byte convergence proofs for
//! DecapodLabs/decapod#2034 (daemonless post-merge workspace & scratch reclamation)
//! and DecapodLabs/decapod#2035 (physical byte accounting, capacity budgets, and
//! N-agent admission), preserving PR #2072 and PR #2161 regressions.

use decapod::core::cloud_workspace::{CloudCustodyRecord, CloudCustodyStore};
use decapod::core::error::DecapodError;
use decapod::core::workspace_capacity;
use decapod::core::workspace_gc::{
    self, CloudCustodyResolver, CloudCustodyStatus, GcOptions, MergeVerification, PrMergeProvider,
    PrMetadata,
};
use decapod::core::workspace_ledger::{
    self, IsolationMode, ManagedResourceState, MergeStrategy, ToolKind,
};
use decapod::core::workspace_lifecycle;
use decapod::core::workspace_storage::{self, StorageCategory};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git should execute");
    assert!(
        out.status.success(),
        "git {:?} in {} failed:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_fixture_repo(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "master"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test Agent"]);
    fs::create_dir_all(dir.join(".decapod/data")).unwrap();
    fs::create_dir_all(dir.join("dist")).unwrap();
    fs::write(dir.join("README.md"), "# Fixture Repo\n").unwrap();
    fs::write(dir.join("package.json"), "{\"name\":\"fixture\"}\n").unwrap();
    // Tracked dist/ file MUST NEVER be classified as reproducible build output!
    fs::write(dir.join("dist/bundle.js"), "console.log('tracked dist');\n").unwrap();
    fs::write(
        dir.join(".gitignore"),
        "target/\n.env\n*.pem\n*.gguf\nevidence/\nlocal-scratch/\n",
    )
    .unwrap();
    fs::write(
        dir.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n",
    )
    .unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "initial commit"]);
    decapod::core::todo::initialize_todo_db(&dir.join(".decapod/data")).unwrap();
}

fn create_registered_worktree(main_repo: &Path, name: &str, branch: &str) -> PathBuf {
    let wt_path = main_repo.join(".decapod/workspaces").join(name);
    fs::create_dir_all(wt_path.parent().unwrap()).unwrap();
    let mut owned = workspace_lifecycle::reserve(main_repo, &wt_path, false).unwrap();
    let base_oid = git(main_repo, &["rev-parse", "master"]);
    git(
        main_repo,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            wt_path.to_str().unwrap(),
            "master",
        ],
    );
    owned.mark_ready().unwrap();
    workspace_ledger::register_worktree_resource(
        main_repo,
        &wt_path,
        owned.invocation(),
        owned.directory_identity(),
        IsolationMode::LinkedWorktree,
        branch,
        &base_oid,
        None,
        Some("test-agent".to_string()),
    )
    .unwrap();
    wt_path
}

fn create_registered_clone(main_repo: &Path, name: &str, branch: &str) -> PathBuf {
    let clone_path = main_repo.join(".decapod/workspaces").join(name);
    fs::create_dir_all(clone_path.parent().unwrap()).unwrap();
    let mut owned = workspace_lifecycle::reserve(main_repo, &clone_path, false).unwrap();
    let base_oid = git(main_repo, &["rev-parse", "master"]);
    git(
        main_repo,
        &[
            "clone",
            "--no-local",
            "--quiet",
            main_repo.to_str().unwrap(),
            clone_path.to_str().unwrap(),
        ],
    );
    git(&clone_path, &["config", "user.email", "test@example.com"]);
    git(&clone_path, &["config", "user.name", "Test Agent"]);
    git(&clone_path, &["checkout", "-qb", branch]);
    owned.mark_ready().unwrap();
    let mut rec = workspace_ledger::register_clone_resource(
        main_repo,
        &clone_path,
        owned.invocation(),
        owned.directory_identity(),
        IsolationMode::StandaloneClone,
        branch,
        &base_oid,
        None,
        Some("test-agent".to_string()),
        None,
    )
    .unwrap();
    // Clear owner_pid to simulate finished clone process (not currently running)
    rec.owner.owner_pid = None;
    workspace_ledger::register_resource(main_repo, rec).unwrap();
    clone_path
}

struct StubPrProvider {
    by_branch: HashMap<String, Result<Option<PrMetadata>, String>>,
}

impl PrMergeProvider for StubPrProvider {
    fn lookup_pr(
        &self,
        _repo_slug: &str,
        branch: &str,
        _head_oid: &str,
    ) -> Result<Option<PrMetadata>, DecapodError> {
        match self.by_branch.get(branch) {
            Some(Ok(pr)) => Ok(pr.clone()),
            Some(Err(msg)) => Err(DecapodError::ValidationError(msg.clone())),
            None => Ok(None),
        }
    }
}

struct StubCloudResolver {
    status: CloudCustodyStatus,
}

impl CloudCustodyResolver for StubCloudResolver {
    fn resolve_custody(
        &self,
        _main_repo: &Path,
        _workspace_path: &Path,
        _record: Option<&CloudCustodyRecord>,
    ) -> CloudCustodyStatus {
        self.status.clone()
    }
}

#[test]
fn externally_provisioned_git_registration_does_not_admit_gc() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    init_fixture_repo(root);
    let external = root.join(".decapod/workspaces/external");
    fs::create_dir_all(external.parent().unwrap()).unwrap();
    let branch = "agent/external/unmanaged";
    git(
        root,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            external.to_str().unwrap(),
            "master",
        ],
    );
    let head = git(&external, &["rev-parse", "HEAD"]);
    let options = workspace_gc::GcOptions {
        dry_run: true,
        force: true,
        process_dir: Some(root.to_path_buf()),
        ..workspace_gc::GcOptions::default()
    };

    let report = workspace_gc::run_gc(root, &options).unwrap();

    assert!(report.would_reclaim.is_empty());
    assert!(report.reclaimed.is_empty());
    assert!(report.skipped.iter().any(|workspace| {
        workspace.path.ends_with("/external") && workspace.reason == "unregistered_workspace"
    }));
    assert_eq!(git(root, &["rev-parse", branch]), head);
}

#[test]
fn test_50_historical_clones_and_worktrees_plus_tracked_dist_preservation() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    init_fixture_repo(&main_repo);
    git(
        &main_repo,
        &["remote", "add", "origin", "https://github.com/example/repo"],
    );
    let merged = git(&main_repo, &["rev-parse", "master"]);
    git(
        &main_repo,
        &["update-ref", "refs/remotes/origin/master", &merged],
    );

    // Write untracked/ignored reproducible & protected artifacts in canonical repo
    fs::create_dir_all(main_repo.join("target/debug")).unwrap();
    fs::write(
        main_repo.join("target/debug/app.o"),
        vec![0xABu8; 64 * 1024],
    )
    .unwrap();
    fs::write(main_repo.join(".env"), "SECRET=1\n").unwrap();
    fs::write(
        main_repo.join("release.pem"),
        "-----BEGIN PRIVATE KEY-----\n",
    )
    .unwrap();
    fs::write(main_repo.join("offline.gguf"), vec![0x42u8; 32 * 1024]).unwrap();
    fs::create_dir_all(main_repo.join("evidence")).unwrap();
    fs::write(
        main_repo.join("evidence/proof.receipt.json"),
        "{\"ok\":true}\n",
    )
    .unwrap();

    // Verify reproducibility classifier cross-references `git ls-files -z`
    let tracked = workspace_storage::git_tracked_files(&main_repo);
    assert_eq!(
        workspace_storage::classify_checkout_path(Path::new("dist/bundle.js"), &tracked, true),
        StorageCategory::TrackedCheckout,
        "tracked dist/ file MUST NEVER be classified as reproducible build output"
    );
    assert_eq!(
        workspace_storage::classify_checkout_path(Path::new("target/debug/app.o"), &tracked, true),
        StorageCategory::ReproducibleBuildOutputs
    );
    assert_eq!(
        workspace_storage::classify_checkout_path(Path::new("release.pem"), &tracked, true),
        StorageCategory::IgnoredNonreproducible
    );
    assert_eq!(
        workspace_storage::classify_checkout_path(Path::new("offline.gguf"), &tracked, true),
        StorageCategory::ModelAssets
    );
    assert_eq!(
        workspace_storage::classify_checkout_path(
            Path::new("evidence/proof.receipt.json"),
            &tracked,
            true
        ),
        StorageCategory::Evidence
    );
    assert_eq!(
        workspace_storage::classify_checkout_path(
            Path::new(".decapod/data/decapod.db"),
            &tracked,
            true
        ),
        StorageCategory::DecapodState
    );

    // Create 26 standalone clones + 26 linked worktrees = 52 historical merged workspaces
    let mut created_paths = Vec::new();
    for i in 0..26 {
        let wt = create_registered_worktree(
            &main_repo,
            &format!("hist-wt-{i:02}"),
            &format!("agent/hist/wt-{i:02}"),
        );
        created_paths.push(wt);
        let cl = create_registered_clone(
            &main_repo,
            &format!("hist-clone-{i:02}"),
            &format!("agent/hist/clone-{i:02}"),
        );
        created_paths.push(cl);
    }

    let storage_before = workspace_storage::measure_repo_storage(&main_repo).unwrap();
    assert_eq!(storage_before.workspaces.len(), 52);
    assert!(storage_before.categories.tracked_checkout.physical_bytes > 0);
    assert!(
        storage_before
            .categories
            .reproducible_build_outputs
            .physical_bytes
            > 0
    );
    assert!(storage_before.categories.model_assets.physical_bytes > 0);
    assert!(storage_before.categories.evidence.physical_bytes > 0);
    assert!(storage_before.categories.decapod_state.physical_bytes > 0);

    let repo = workspace_ledger::canonical_repo_id(&main_repo);
    let by_branch = (0..26)
        .map(|index| {
            (
                format!("agent/hist/clone-{index:02}"),
                Ok(Some(PrMetadata {
                    repo: repo.clone(),
                    number: index + 1,
                    state: "MERGED".to_string(),
                    merged: true,
                    is_draft: false,
                    head_oid: merged.clone(),
                    head_repo: Some(repo.clone()),
                    base_ref: "master".to_string(),
                    merge_commit_oid: Some(merged.clone()),
                    merged_at: Some("2026-12-04T00:00:00Z".to_string()),
                    observation_digest: Some(format!("sha256:{}", "1".repeat(64))),
                })),
            )
        })
        .collect();
    let provider = StubPrProvider { by_branch };

    // Dry run must NOT remove anything
    let dry = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: true,
            ..Default::default()
        },
        Some(&provider),
        None,
    )
    .unwrap();
    assert_eq!(dry.would_reclaim.len(), 52);
    assert!(dry.reclaimed.is_empty());
    assert!(created_paths.iter().all(|p| p.exists()));

    // Apply GC -> reclaims all 52 historical workspaces with immutable receipts!
    let applied = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            ..Default::default()
        },
        Some(&provider),
        None,
    )
    .unwrap();
    assert_eq!(
        applied.reclaimed.len(),
        52,
        "all 52 merged workspaces reclaimed"
    );
    assert!(applied.physical_bytes_reclaimed > 0);
    assert!(created_paths.iter().all(|p| !p.exists()));
    assert!(
        main_repo.join(".decapod/data/decapod.db").is_file(),
        ".decapod/data/decapod.db must always be preserved"
    );
    assert!(
        main_repo.join("dist/bundle.js").is_file(),
        "tracked dist/bundle.js must remain untouched"
    );

    // Every reclaimed record must have an immutable ReclaimReceipt
    let ledger = workspace_ledger::list_resources(&main_repo).unwrap();
    let reclaimed_records: Vec<_> = ledger
        .iter()
        .filter(|r| r.state == ManagedResourceState::Reclaimed)
        .collect();
    assert_eq!(reclaimed_records.len(), 52);
    for rec in &reclaimed_records {
        assert!(rec.reclaim_receipt.is_some());
        // Verify immutability: trying to mutate a Reclaimed record fails!
        let err = workspace_ledger::transition_state(
            &main_repo,
            &rec.resource_id,
            rec.generation,
            ManagedResourceState::Active,
            Default::default(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("WORKSPACE_LEDGER_RECEIPT_IMMUTABLE"),
            "{err}"
        );
    }
}

#[test]
fn test_merge_verification_strategies_and_negative_cases() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    init_fixture_repo(&main_repo);
    let repo_slug = workspace_ledger::canonical_repo_id(&main_repo);

    // 1. Merge commit strategy
    let wt_merge = create_registered_worktree(&main_repo, "wt-merge", "agent/merge-commit");
    fs::write(wt_merge.join("merge_feature.txt"), "merged\n").unwrap();
    git(&wt_merge, &["add", "merge_feature.txt"]);
    git(&wt_merge, &["commit", "-qm", "merge feature"]);
    let merge_head = git(&wt_merge, &["rev-parse", "HEAD"]);
    git(
        &main_repo,
        &["merge", "--no-ff", "-qm", "merge pr", "agent/merge-commit"],
    );
    match workspace_gc::verify_merge(
        &main_repo,
        &wt_merge,
        "agent/merge-commit",
        &merge_head,
        "master",
        None,
    ) {
        MergeVerification::Verified(ev) => {
            assert_eq!(ev.strategy, MergeStrategy::MergeCommit);
            assert!(ev.patch_equivalence);
        }
        other => panic!("expected Verified merge commit, got {other:?}"),
    }

    // 2. Rebase strategy (`git cherry` patch equivalence)
    let wt_rebase = create_registered_worktree(&main_repo, "wt-rebase", "agent/rebased");
    fs::write(wt_rebase.join("rebased.txt"), "rebased change\n").unwrap();
    git(&wt_rebase, &["add", "rebased.txt"]);
    git(&wt_rebase, &["commit", "-qm", "rebased feature"]);
    let rebased_head = git(&wt_rebase, &["rev-parse", "HEAD"]);
    // Advance master with an unrelated commit first so cherry-pick produces a
    // distinct commit SHA with identical patch-id (genuine rebase/cherry-pick).
    fs::write(main_repo.join("base_advance.txt"), "moved base\n").unwrap();
    git(&main_repo, &["add", "base_advance.txt"]);
    git(&main_repo, &["commit", "-qm", "advance master"]);
    git(&main_repo, &["cherry-pick", &rebased_head]);
    match workspace_gc::verify_merge(
        &main_repo,
        &wt_rebase,
        "agent/rebased",
        &rebased_head,
        "master",
        None,
    ) {
        MergeVerification::Verified(ev) => {
            assert_eq!(ev.strategy, MergeStrategy::Rebase);
            assert!(ev.patch_equivalence);
        }
        other => panic!("expected Verified rebase via git cherry, got {other:?}"),
    }

    // 3. Squash strategy via authenticated PrMergeProvider
    let wt_squash = create_registered_worktree(&main_repo, "wt-squash", "agent/squashed");
    fs::write(wt_squash.join("sq1.txt"), "part 1\n").unwrap();
    git(&wt_squash, &["add", "sq1.txt"]);
    git(&wt_squash, &["commit", "-qm", "sq commit 1"]);
    fs::write(wt_squash.join("sq2.txt"), "part 2\n").unwrap();
    git(&wt_squash, &["add", "sq2.txt"]);
    git(&wt_squash, &["commit", "-qm", "sq commit 2"]);
    let squash_head = git(&wt_squash, &["rev-parse", "HEAD"]);

    // Create squash commit on master
    git(&main_repo, &["merge", "--squash", "agent/squashed"]);
    git(&main_repo, &["commit", "-qm", "squash PR #42"]);
    let squash_commit = git(&main_repo, &["rev-parse", "HEAD"]);

    let mut pr_map = HashMap::new();
    pr_map.insert(
        "agent/squashed".to_string(),
        Ok(Some(PrMetadata {
            repo: repo_slug.clone(),
            number: 42,
            state: "MERGED".to_string(),
            merged: true,
            is_draft: false,
            head_oid: squash_head.clone(),
            head_repo: Some(repo_slug.clone()),
            base_ref: "master".to_string(),
            merge_commit_oid: Some(squash_commit.clone()),
            merged_at: Some("2026-12-03T00:00:00Z".to_string()),
            observation_digest: None,
        })),
    );
    let provider = StubPrProvider { by_branch: pr_map };
    match workspace_gc::verify_merge(
        &main_repo,
        &wt_squash,
        "agent/squashed",
        &squash_head,
        "master",
        Some(&provider),
    ) {
        MergeVerification::Verified(ev) => {
            assert_eq!(ev.strategy, MergeStrategy::Squash);
            assert_eq!(ev.pr_number, Some(42));
            assert!(ev.patch_equivalence);
        }
        other => panic!("expected Verified squash PR, got {other:?}"),
    }

    // 4. Negative cases: Draft, Closed-unmerged, Fork collision, Offline fail-closed
    let wt_unmerged = create_registered_worktree(&main_repo, "wt-unmerged", "agent/unmerged");
    fs::write(wt_unmerged.join("unmerged.txt"), "not merged\n").unwrap();
    git(&wt_unmerged, &["add", "unmerged.txt"]);
    git(&wt_unmerged, &["commit", "-qm", "wip"]);
    let unmerged_head = git(&wt_unmerged, &["rev-parse", "HEAD"]);

    let cases = [
        (
            "draft",
            Ok(Some(PrMetadata {
                repo: repo_slug.clone(),
                number: 101,
                state: "OPEN".to_string(),
                merged: false,
                is_draft: true,
                head_oid: unmerged_head.clone(),
                head_repo: Some(repo_slug.clone()),
                base_ref: "master".to_string(),
                merge_commit_oid: None,
                merged_at: None,
                observation_digest: None,
            })),
            false,
        ),
        (
            "closed_unmerged",
            Ok(Some(PrMetadata {
                repo: repo_slug.clone(),
                number: 102,
                state: "CLOSED".to_string(),
                merged: false,
                is_draft: false,
                head_oid: unmerged_head.clone(),
                head_repo: Some(repo_slug.clone()),
                base_ref: "master".to_string(),
                merge_commit_oid: None,
                merged_at: None,
                observation_digest: None,
            })),
            false,
        ),
        (
            "fork_collision",
            Ok(Some(PrMetadata {
                repo: repo_slug.clone(),
                number: 103,
                state: "MERGED".to_string(),
                merged: true,
                is_draft: false,
                head_oid: unmerged_head.clone(),
                head_repo: Some("evil-fork/repo".to_string()),
                base_ref: "master".to_string(),
                merge_commit_oid: Some(squash_commit.clone()),
                merged_at: Some("2026-12-03T00:00:00Z".to_string()),
                observation_digest: None,
            })),
            false,
        ),
        (
            "offline_error",
            Err("network unreachable".to_string()),
            true,
        ),
    ];

    for (label, response, expect_unavailable) in cases {
        let mut m = HashMap::new();
        m.insert("agent/unmerged".to_string(), response);
        let p = StubPrProvider { by_branch: m };
        let v = workspace_gc::verify_merge(
            &main_repo,
            &wt_unmerged,
            "agent/unmerged",
            &unmerged_head,
            "master",
            Some(&p),
        );
        if expect_unavailable {
            assert!(
                matches!(v, MergeVerification::Unavailable(_)),
                "{label} must fail closed as Unavailable, got {v:?}"
            );
        } else {
            assert!(
                matches!(v, MergeVerification::NotMerged(_)),
                "{label} must be rejected as NotMerged, got {v:?}"
            );
        }
    }
}

#[test]
fn test_uniqueness_preservation_and_force_safety_refusal() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    init_fixture_repo(&main_repo);

    // 1. Dirty worktree -> preserved even under `workspace gc --apply --force`
    let wt_dirty = create_registered_worktree(&main_repo, "wt-dirty", "agent/u-dirty");
    fs::write(wt_dirty.join("uncommitted.txt"), "do not lose\n").unwrap();

    // 2. Hidden index flag (`assume-unchanged`) -> preserved even under `--force`
    let wt_hidden = create_registered_worktree(&main_repo, "wt-hidden", "agent/u-hidden");
    git(
        &wt_hidden,
        &["update-index", "--assume-unchanged", "README.md"],
    );

    // 3. Stash in standalone clone -> preserved even under `--force`
    let clone_stash = create_registered_clone(&main_repo, "clone-stash", "agent/u-stash");
    fs::write(clone_stash.join("README.md"), "stashed work\n").unwrap();
    git(&clone_stash, &["stash", "push", "-qm", "important stash"]);

    // 4. Reflog-only unique commit (commit then reset --hard HEAD~1) -> preserved even under `--force`
    let wt_reflog = create_registered_worktree(&main_repo, "wt-reflog", "agent/u-reflog");
    fs::write(wt_reflog.join("lost_commit.txt"), "in reflog only\n").unwrap();
    git(&wt_reflog, &["add", "lost_commit.txt"]);
    git(&wt_reflog, &["commit", "-qm", "ephemeral reflog commit"]);
    git(&wt_reflog, &["reset", "--hard", "HEAD~1"]);

    // 5. Extra local ref/tag in standalone clone -> preserved even under `--force`
    let clone_refs = create_registered_clone(&main_repo, "clone-refs", "agent/u-refs");
    git(&clone_refs, &["checkout", "-qb", "side-experiment"]);
    fs::write(clone_refs.join("side.txt"), "side branch\n").unwrap();
    git(&clone_refs, &["add", "side.txt"]);
    git(&clone_refs, &["commit", "-qm", "side commit"]);
    git(&clone_refs, &["checkout", "-q", "agent/u-refs"]);

    // 6. Ignored non-reproducible asset (.env / signing key) -> preserved even under `--force`
    let wt_ignored = create_registered_worktree(&main_repo, "wt-ignored", "agent/u-ignored");
    fs::write(wt_ignored.join("signing.pem"), "SECRET KEY\n").unwrap();

    // 7. Symlink escape -> preserved & target untouched even under `--force`
    let outside = tmp.path().join("outside-precious");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("precious.txt"), "untouched").unwrap();
    let symlink_ws = main_repo.join(".decapod/workspaces/wt-symlink-escape");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &symlink_ws).unwrap();

    // 8. Inode swap -> identity mismatch preserved even under `--force`
    let wt_swapped = create_registered_clone(&main_repo, "clone-swapped", "agent/u-swapped");
    fs::remove_dir_all(&wt_swapped).unwrap();
    fs::create_dir_all(&wt_swapped).unwrap();
    fs::write(wt_swapped.join("swapped.txt"), "different inode\n").unwrap();

    // 9. Legacy pre-receipt directory (no lifecycle receipt, no git worktree registration)
    let legacy_dir = main_repo.join(".decapod/workspaces/legacy-pre-receipt");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::write(legacy_dir.join("notes.txt"), "historical operator files\n").unwrap();

    // Authenticate the two standalone merges so these cases exercise local
    // retention checks after merge admission.
    git(
        &main_repo,
        &["remote", "add", "origin", "https://github.com/example/repo"],
    );
    let merged = git(&main_repo, &["rev-parse", "master"]);
    git(
        &main_repo,
        &["update-ref", "refs/remotes/origin/master", &merged],
    );
    let repo = workspace_ledger::canonical_repo_id(&main_repo);
    let by_branch = [("agent/u-stash", 41), ("agent/u-refs", 42)]
        .into_iter()
        .map(|(branch, number)| {
            (
                branch.to_string(),
                Ok(Some(PrMetadata {
                    repo: repo.clone(),
                    number,
                    state: "MERGED".to_string(),
                    merged: true,
                    is_draft: false,
                    head_oid: merged.clone(),
                    head_repo: Some(repo.clone()),
                    base_ref: "master".to_string(),
                    merge_commit_oid: Some(merged.clone()),
                    merged_at: Some("2026-12-04T00:00:00Z".to_string()),
                    observation_digest: Some(format!("sha256:{}", "1".repeat(64))),
                })),
            )
        })
        .collect();
    let provider = StubPrProvider { by_branch };
    let report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: true,

            include_scratch: true,
            legacy_plan: true,
            ..Default::default()
        },
        Some(&provider),
        None,
    )
    .unwrap();

    assert!(
        report.reclaimed.is_empty(),
        "NONE of the 9 protected workspaces may be deleted even with --force: {:?}",
        report.reclaimed
    );
    assert!(wt_dirty.exists());
    assert!(wt_hidden.exists());
    assert!(clone_stash.exists());
    assert!(wt_reflog.exists());
    assert!(clone_refs.exists());
    assert!(wt_ignored.exists());
    assert!(outside.join("precious.txt").exists());
    assert!(wt_swapped.exists());
    assert!(legacy_dir.exists());

    // Verify exact skip reasons
    let reasons: HashMap<&str, &str> = report
        .skipped
        .iter()
        .map(|s| (s.path.as_str(), s.reason.as_str()))
        .collect();
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("wt-dirty") && *r == "dirty_workspace")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("wt-hidden") && *r == "hidden_index_flags")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("clone-stash") && *r == "unclaimed_stash")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("wt-reflog") && *r == "reflog_unique_commits")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("clone-refs") && *r == "extra_local_refs")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("wt-ignored") && *r == "ignored_nonreproducible_assets")
    );
    assert!(
        reasons
            .iter()
            .any(|(p, r)| p.ends_with("clone-swapped") && *r == "identity_mismatch")
    );

    // Verify legacy backfill plan reports LegacyUnverified without forging receipts
    assert!(
        report.legacy_plan.iter().any(|e| {
            e.path.ends_with("legacy-pre-receipt")
                && e.state == ManagedResourceState::LegacyUnverified
                && !e.operator_steps.is_empty()
        }),
        "legacy plan must include pre-receipt directory: {:?}",
        report.legacy_plan
    );
}

#[test]
fn test_early_build_scratch_reclamation_and_live_process_protection() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    init_fixture_repo(&main_repo);

    // Scratch 1: dead owner PID -> reclaimed immediately without waiting for PR merge!
    let dead_scratch = tmp.path().join("scratch-dead-cargo-target");
    fs::create_dir_all(&dead_scratch).unwrap();
    fs::write(dead_scratch.join("artifact.rlib"), vec![0x77u8; 128 * 1024]).unwrap();
    let mut dead_rec = workspace_ledger::register_build_scratch_resource(
        &main_repo,
        &dead_scratch,
        ToolKind::Cargo,
        Some("feat_dead001".to_string()),
        None,
    )
    .unwrap();
    // Set PID to an invalid/dead high PID
    dead_rec.owner.owner_pid = Some(999_999);
    workspace_ledger::register_resource(&main_repo, dead_rec).unwrap();

    // Scratch 2: live owner PID (current process) -> preserved!
    let live_scratch = tmp.path().join("scratch-live-cargo-target");
    fs::create_dir_all(&live_scratch).unwrap();
    fs::write(live_scratch.join("live.rlib"), vec![0x88u8; 64 * 1024]).unwrap();
    workspace_ledger::register_build_scratch_resource(
        &main_repo,
        &live_scratch,
        ToolKind::Cargo,
        Some("feat_live001".to_string()),
        None,
    )
    .unwrap();

    let report = workspace_gc::run_gc(
        &main_repo,
        &GcOptions {
            dry_run: false,
            include_scratch: true,
            ..Default::default()
        },
    )
    .unwrap();

    assert!(
        !dead_scratch.exists(),
        "finished BuildScratch must reclaim immediately"
    );
    assert!(
        live_scratch.exists(),
        "live-owner BuildScratch must be preserved"
    );
    assert!(
        report
            .reclaimed
            .iter()
            .any(|r| r.kind == "build_scratch" && r.receipt_id.is_some())
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|s| s.reason == "scratch_owner_active")
    );
}

#[test]
fn test_cloud_custody_fail_closed_and_zero_shadow_sqlite() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("cloud-repo");
    fs::create_dir_all(&main_repo).unwrap();
    git(&main_repo, &["init", "-q", "-b", "master"]);
    git(&main_repo, &["config", "user.email", "test@example.com"]);
    git(&main_repo, &["config", "user.name", "Test Agent"]);
    fs::create_dir_all(main_repo.join(".decapod")).unwrap();
    fs::write(main_repo.join("README.md"), "cloud repo\n").unwrap();
    fs::write(
        main_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"cloud\"\nbase_branch = \"master\"\n",
    )
    .unwrap();
    git(&main_repo, &["add", "."]);
    git(&main_repo, &["commit", "-qm", "cloud init"]);

    let cloud_db = main_repo.join(".decapod/data/decapod.db");
    assert!(
        !cloud_db.exists(),
        "Cloud repo must start without decapod.db"
    );

    // Create a Cloud worktree (registers in machine-local Cloud ledger, ZERO shadow SQLite!)
    let wt_cloud = create_registered_worktree(&main_repo, "cloud-wt-1", "agent/cloud/task-1");
    assert!(
        !cloud_db.exists(),
        "Cloud workspace lifecycle/ledger MUST NEVER create shadow .decapod/data/decapod.db!"
    );

    let custody_dir = tmp.path().join("cloud-custody");
    let custody_store = CloudCustodyStore::at(&custody_dir);
    custody_store
        .save(
            &main_repo,
            &CloudCustodyRecord {
                version: 1,
                origin: "https://cloud.example".to_string(),
                project_id: "proj_1".to_string(),
                repository: None,
                task_id: "feat_cloud1".to_string(),
                task_title: "Cloud task".to_string(),
                native_task_version: 1,
                workspace_id: "ws_1".to_string(),
                worktree_path: wt_cloud.clone(),
                branch: "agent/cloud/task-1".to_string(),
                actor: "test-agent".to_string(),
                custody_id: "cust_001".to_string(),
                pending_operation_id: Some("op_pending_99".to_string()),
                pending_custody_id: None,
                pending_native_task_version: None,
                task_revision: Some(1),
                fencing_generation: Some(1),
                expires_at: None,
                invocation_id: None,
                container_expected: false,
                container_runtime: None,
                container_name: None,
                container_id: None,
            },
        )
        .unwrap();

    // 1. Default offline resolver with pending operation -> MUST fail closed even with --force!
    let pending_report = workspace_gc::run_gc(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: true,
            cloud_custody_store: Some(custody_store.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        wt_cloud.exists(),
        "Cloud pending operation must preserve checkout"
    );
    assert!(
        pending_report
            .skipped
            .iter()
            .any(|s| s.reason == "cloud_pending_operation")
    );
    assert!(
        !cloud_db.exists(),
        "GC in Cloud mode must NEVER create decapod.db"
    );

    // 2. Unresolved offline Cloud state -> MUST fail closed even with --force!
    let unresolved = StubCloudResolver {
        status: CloudCustodyStatus::Unresolved("offline".to_string()),
    };
    let unresolved_report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: true,
            cloud_custody_store: Some(custody_store.clone()),
            ..Default::default()
        },
        None,
        Some(&unresolved),
    )
    .unwrap();
    assert!(
        wt_cloud.exists(),
        "Unresolved Cloud state must preserve checkout"
    );
    assert!(
        unresolved_report
            .skipped
            .iter()
            .any(|s| s.reason == "cloud_state_unresolved")
    );

    // 3. Released Cloud custody -> reclaims cleanly & still ZERO shadow SQLite!
    let released = StubCloudResolver {
        status: CloudCustodyStatus::Released,
    };
    let released_report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: false,
            cloud_custody_store: Some(custody_store),
            ..Default::default()
        },
        None,
        Some(&released),
    )
    .unwrap();
    assert!(
        !wt_cloud.exists(),
        "Released merged Cloud workspace should reclaim"
    );
    assert_eq!(released_report.reclaimed.len(), 1);
    assert!(!cloud_db.exists(), "Zero shadow SQLite DB after Cloud GC!");
}

#[test]
fn test_capacity_budgets_auto_gc_before_denial_and_n_agent_waves_convergence() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("wave-repo");
    init_fixture_repo(&main_repo);
    // Add a 128 KiB tracked payload so physical byte delta per wave is clearly measurable
    fs::write(main_repo.join("payload.bin"), vec![0x5Au8; 128 * 1024]).unwrap();
    git(&main_repo, &["add", "payload.bin"]);
    git(&main_repo, &["commit", "-qm", "add payload"]);

    let baseline_bytes = workspace_storage::measure_directory_bytes(&main_repo).physical_bytes;
    let mut wave_metrics = Vec::new();

    for wave_size in [1usize, 10, 25, 40] {
        let mut wave_paths = Vec::new();
        for i in 0..wave_size {
            let wt = create_registered_worktree(
                &main_repo,
                &format!("wave-{wave_size}-{i:02}"),
                &format!("agent/wave-{wave_size}/t-{i:02}"),
            );
            // Simulate reproducible build scratch inside each workspace
            fs::create_dir_all(wt.join("target/debug")).unwrap();
            fs::write(wt.join("target/debug/out.o"), vec![0x33u8; 32 * 1024]).unwrap();
            wave_paths.push(wt);
        }
        let peak_bytes = workspace_storage::measure_directory_bytes(&main_repo).physical_bytes;
        assert!(
            peak_bytes > baseline_bytes,
            "wave {wave_size} peak ({peak_bytes}) must exceed baseline ({baseline_bytes})"
        );

        let gc = workspace_gc::run_gc(
            &main_repo,
            &GcOptions {
                dry_run: false,
                include_scratch: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(gc.reclaimed.len(), wave_size);
        assert!(wave_paths.iter().all(|p| !p.exists()));

        let post_bytes = workspace_storage::measure_directory_bytes(&main_repo).physical_bytes;
        let ws_root = main_repo.join(".decapod/workspaces");
        let ws_post_bytes = if ws_root.exists() {
            workspace_storage::measure_directory_bytes(&ws_root).physical_bytes
        } else {
            0
        };
        let decapod_data_bytes =
            workspace_storage::measure_directory_bytes(&main_repo.join(".decapod/data"))
                .physical_bytes;
        // Post-quiescence workspace physical bytes must converge back to ~0, and total non-DB
        // physical bytes must converge back to canonical_repo baseline (never capping decapod.db).
        assert!(
            ws_post_bytes <= 64 * 1024,
            "wave {wave_size} workspaces did not converge to ~0 bytes: ws_post_bytes={ws_post_bytes}"
        );
        let non_db_post = post_bytes.saturating_sub(decapod_data_bytes);
        assert!(
            non_db_post <= baseline_bytes + 512 * 1024,
            "wave {wave_size} failed physical convergence: baseline={baseline_bytes} peak={peak_bytes} post={post_bytes} decapod_data={decapod_data_bytes} non_db_post={non_db_post}"
        );
        wave_metrics.push((
            wave_size,
            baseline_bytes,
            peak_bytes,
            post_bytes,
            ws_post_bytes,
            decapod_data_bytes,
        ));
    }

    eprintln!("=== #2034/#2035 Physical Byte Convergence Measurements ===");
    for (n, base, peak, post, ws_post, db_bytes) in &wave_metrics {
        eprintln!(
            "wave_n={n:2}: baseline={base} B, peak={peak} B, post_quiescence={post} B (workspaces={ws_post} B, decapod_data={db_bytes} B), reclaimed_delta={} B",
            peak.saturating_sub(*post)
        );
    }

    // Now test N-agent capacity admission: max_concurrent_workspaces = 2
    fs::write(
        main_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[workspace]\nmax_concurrent_workspaces = 2\nmin_free_bytes = 1\n",
    )
    .unwrap();
    git(&main_repo, &["add", ".decapod/config.toml"]);
    git(
        &main_repo,
        &["commit", "-qm", "set max_concurrent_workspaces=2"],
    );
    let base_oid = git(&main_repo, &["rev-parse", "master"]);
    let workspaces_dir = main_repo.join(".decapod/workspaces");

    // Create 2 merged (reclaimable) workspaces -> admission triggers bounded GC once and SUCCEEDS!
    let _w1 = create_registered_worktree(&main_repo, "cap-merged-1", "agent/cap/m1");
    let _w2 = create_registered_worktree(&main_repo, "cap-merged-2", "agent/cap/m2");
    let admitted = workspace_capacity::admit_new_workspace(
        &main_repo,
        &workspaces_dir,
        &base_oid,
        false,
        None,
    )
    .expect("admission must run bounded GC and admit once merged workspaces reclaim");
    assert!(admitted.gc_invoked);
    assert!(admitted.gc_reclaimed_bytes > 0);

    // Create 2 unmerged (live/non-reclaimable) workspaces -> admission MUST deny with WORKSPACE_CAPACITY_EXCEEDED!
    let live1 = create_registered_worktree(&main_repo, "cap-live-1", "agent/cap/l1");
    fs::write(live1.join("a.txt"), "live1\n").unwrap();
    git(&live1, &["add", "a.txt"]);
    git(&live1, &["commit", "-qm", "live1"]);
    let live2 = create_registered_worktree(&main_repo, "cap-live-2", "agent/cap/l2");
    fs::write(live2.join("b.txt"), "live2\n").unwrap();
    git(&live2, &["add", "b.txt"]);
    git(&live2, &["commit", "-qm", "live2"]);

    let err = workspace_capacity::admit_new_workspace(
        &main_repo,
        &workspaces_dir,
        &base_oid,
        true, // also proves container clone admission path!
        None,
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("WORKSPACE_CAPACITY_EXCEEDED"), "{msg}");
    assert!(msg.contains("reclaimable_bytes"), "{msg}");
    assert!(msg.contains("live_bytes"), "{msg}");
    assert!(msg.contains("uncertain_bytes"), "{msg}");
}

#[test]
fn test_bounded_latency_on_155_worktrees() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("scale-repo");
    init_fixture_repo(&main_repo);

    // Create 155 lightweight worktree directories (mixed registered & legacy)
    let workspaces_dir = main_repo.join(".decapod/workspaces");
    fs::create_dir_all(&workspaces_dir).unwrap();
    for i in 0..155 {
        let dir = workspaces_dir.join(format!("scale-wt-{i:03}"));
        fs::create_dir_all(&dir).unwrap();
    }

    let start = Instant::now();
    let report = workspace_gc::run_gc(
        &main_repo,
        &GcOptions {
            dry_run: true,
            max_wall_clock: Some(Duration::from_millis(250)),
            max_candidates: Some(32),
            ..Default::default()
        },
    )
    .unwrap();
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "bounded GC on 155 workspaces must stay well below timeout: took {elapsed:?}"
    );
    assert!(
        report.budget_exhausted,
        "bounded pass must enforce candidate/time cap"
    );
    assert!(report.remaining_candidates > 0);
    assert!(report.evaluated_candidates <= 32);
}

#[test]
fn test_cli_workspace_gc_and_storage_json() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("cli-repo");
    init_fixture_repo(&main_repo);
    let _wt = create_registered_worktree(&main_repo, "cli-wt-1", "agent/cli/wt-1");

    let bin = env!("CARGO_BIN_EXE_decapod");
    let storage_out = Command::new(bin)
        .current_dir(&main_repo)
        .env("DECAPOD_AGENT_ID", "cli-test")
        .args(["workspace", "storage", "--json"])
        .output()
        .expect("run decapod workspace storage --json");
    assert!(
        storage_out.status.success(),
        "workspace storage failed: {}",
        String::from_utf8_lossy(&storage_out.stderr)
    );
    let storage_json: serde_json::Value = serde_json::from_slice(&storage_out.stdout).unwrap();
    assert_eq!(storage_json["backend_mode"], "local");
    assert!(storage_json["categories"]["git_packs"].is_object());
    assert!(storage_json["categories"]["tracked_checkout"].is_object());
    assert!(storage_json["categories"]["reproducible_build_outputs"].is_object());
    assert!(storage_json["categories"]["decapod_state"].is_object());

    let gc_out = Command::new(bin)
        .current_dir(&main_repo)
        .env("DECAPOD_AGENT_ID", "cli-test")
        .args(["workspace", "gc", "--dry-run", "--json", "--legacy-plan"])
        .output()
        .expect("run decapod workspace gc --dry-run --json");
    assert!(
        gc_out.status.success(),
        "workspace gc failed: {}",
        String::from_utf8_lossy(&gc_out.stderr)
    );
    let gc_json: serde_json::Value = serde_json::from_slice(&gc_out.stdout).unwrap();
    assert_eq!(gc_json["dry_run"], true);
    assert_eq!(gc_json["would_reclaim"].as_array().unwrap().len(), 1);

    // Also verify RPC ops `workspace.storage` and `workspace.gc`
    let rpc_storage = Command::new(bin)
        .current_dir(&main_repo)
        .env("DECAPOD_AGENT_ID", "cli-test")
        .args(["rpc", "--op", "workspace.storage"])
        .output()
        .expect("run decapod rpc --op workspace.storage");
    assert!(
        rpc_storage.status.success(),
        "rpc workspace.storage failed: {}",
        String::from_utf8_lossy(&rpc_storage.stderr)
    );
    let rpc_storage_json: serde_json::Value = serde_json::from_slice(&rpc_storage.stdout).unwrap();
    assert_eq!(rpc_storage_json["success"], true);
    assert_eq!(rpc_storage_json["result"]["backend_mode"], "local");

    let rpc_gc = Command::new(bin)
        .current_dir(&main_repo)
        .env("DECAPOD_AGENT_ID", "cli-test")
        .args([
            "rpc",
            "--op",
            "workspace.gc",
            "--params",
            "{\"dry_run\":true,\"legacy_plan\":true}",
        ])
        .output()
        .expect("run decapod rpc --op workspace.gc");
    assert!(
        rpc_gc.status.success(),
        "rpc workspace.gc failed: {}",
        String::from_utf8_lossy(&rpc_gc.stderr)
    );
    let rpc_gc_json: serde_json::Value = serde_json::from_slice(&rpc_gc.stdout).unwrap();
    assert_eq!(rpc_gc_json["success"], true);
    assert_eq!(rpc_gc_json["result"]["dry_run"], true);
}

#[test]
fn test_dactyl_024_forge_observation_and_cleanup_receipt_sanitization() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("forge-repo");
    init_fixture_repo(&main_repo);

    // Prepare a squashed branch on master
    let wt = create_registered_worktree(&main_repo, "wt-forge-sq", "agent/forge/sq");
    fs::write(wt.join("forge_feature.txt"), "forge verified\n").unwrap();
    git(&wt, &["add", "forge_feature.txt"]);
    git(&wt, &["commit", "-qm", "forge feature"]);
    let head_oid = git(&wt, &["rev-parse", "HEAD"]);
    git(&main_repo, &["merge", "--squash", "agent/forge/sq"]);
    git(&main_repo, &["commit", "-qm", "squash forge PR #99"]);
    let merge_commit = git(&main_repo, &["rev-parse", "HEAD"]);

    let repo_id = dactyl_db::RepositoryIdentity::github("DecapodLabs", "fixture").unwrap();

    // 1. Unverified hint MUST fail closed into Unavailable!
    let unverified = dactyl_db::PullRequestObservation::from_unverified_hint(
        repo_id.clone(),
        Some(99),
        Some("agent/forge/sq".to_string()),
        Some(head_oid.clone()),
        "user claimed merged",
    )
    .unwrap();
    let v_unverified = workspace_gc::validate_forge_observation(
        &unverified,
        "DecapodLabs/fixture",
        &head_oid,
        "master",
    );
    assert!(
        matches!(v_unverified, MergeVerification::Unavailable(_)),
        "unverified hint must fail closed: {v_unverified:?}"
    );

    // 2. Authenticated Dactyl PullRequestObservation with valid observation_digest succeeds!
    let mut auth_obs = dactyl_db::PullRequestObservation {
        schema_version: dactyl_db::FORGE_OBSERVATION_SCHEMA_VERSION,
        repository: repo_id.clone(),
        pr_number: Some(99),
        state: dactyl_db::MergeObservationState::Merged,
        unknown_reason: None,
        unknown_detail: None,
        merge_method: dactyl_db::MergeMethodObserved::Squash,
        base_ref: Some("master".to_string()),
        base_sha: Some(merge_commit.clone()),
        head_ref: Some("agent/forge/sq".to_string()),
        head_sha: Some(head_oid.clone()),
        expected_candidate_sha: Some(head_oid.clone()),
        merge_commit_sha: Some(merge_commit.clone()),
        merged_at: Some("2026-12-04T00:00:00Z".to_string()),
        head_ref_deleted: Some(true),
        alternate_merge_paths_blocked_proven: false,
        required_checks: Vec::new(),
        branch_protection: None,
        cache: dactyl_db::CacheProvenance::default(),
        authenticated_observation: true,
        observation_digest: String::new(),
    };
    auth_obs.observation_digest = auth_obs.compute_digest().unwrap();
    let verified = workspace_gc::verify_merge_with_forge_observation(
        &main_repo, &wt, &head_oid, "master", &auth_obs,
    );
    match verified {
        MergeVerification::Verified(ev) => {
            assert_eq!(ev.strategy, MergeStrategy::Squash);
            assert_eq!(
                ev.forge_observation_digest.as_deref(),
                Some(auth_obs.observation_digest.as_str())
            );
        }
        other => panic!("expected Verified Dactyl forge observation, got {other:?}"),
    }

    // 3. Stale cache unknown observation MUST fail closed!
    let stale_obs = dactyl_db::PullRequestObservation::unknown_for_query(
        &dactyl_db::PullRequestObservationQuery::by_number(repo_id, 99),
        dactyl_db::ObservationUnknownReason::StaleCache,
        "stale cache",
        dactyl_db::CacheProvenance::default(),
        false,
    )
    .unwrap();
    assert!(matches!(
        workspace_gc::validate_forge_observation(
            &stale_obs,
            "DecapodLabs/fixture",
            &head_oid,
            "master",
        ),
        MergeVerification::Unavailable(_)
    ));

    // 4. LocalScratchDriver + CleanupEffectReceipt privacy sanitization
    let scratch_dir = tmp.path().join("dactyl-scratch-target");
    fs::create_dir_all(&scratch_dir).unwrap();
    fs::write(scratch_dir.join("lib.rlib"), vec![0xCDu8; 32 * 1024]).unwrap();
    let mut rec = workspace_ledger::register_build_scratch_resource(
        &main_repo,
        &scratch_dir,
        ToolKind::Cargo,
        Some("feat_dactyl164".to_string()),
        None,
    )
    .unwrap();
    assert!(
        scratch_dir
            .join(dactyl_db::SCRATCH_OWNERSHIP_SIDECAR)
            .is_file(),
        "register_build_scratch_resource must stamp Dactyl ownership sidecar"
    );
    rec.owner.owner_pid = Some(999_999);
    workspace_ledger::register_resource(&main_repo, rec.clone()).unwrap();

    let gc = workspace_gc::run_gc(
        &main_repo,
        &GcOptions {
            dry_run: false,
            include_scratch: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        gc.reclaimed.iter().any(
            |r| r.resource_id.as_deref() == Some(rec.resource_id.as_str())
                && r.kind == "build_scratch"
        ),
        "LocalScratchDriver reclaim entry must be present in gc.reclaimed: {:?}",
        gc.reclaimed
    );
    assert!(
        !scratch_dir.exists(),
        "LocalScratchDriver must retire finished scratch"
    );
    let updated = workspace_ledger::get_resource(&main_repo, &rec.resource_id)
        .unwrap()
        .unwrap();
    let rr = updated.reclaim_receipt.expect("reclaim receipt must exist");
    let eff = rr
        .cleanup_effect_receipt
        .expect("Dactyl CleanupEffectReceipt must be sealed on reclaim");
    eff.validate().expect("CleanupEffectReceipt must validate");
    let eff_json = serde_json::to_string(&eff).unwrap();
    assert!(
        !eff_json.contains(tmp.path().to_str().unwrap()),
        "CleanupEffectReceipt must never leak raw host paths: {eff_json}"
    );
    let summary = rr.sanitized_summary.expect("sanitized_summary must exist");
    let summary_json = serde_json::to_string(&summary).unwrap();
    assert!(
        !summary_json.contains(tmp.path().to_str().unwrap()),
        "sanitized_summary must never leak raw host paths: {summary_json}"
    );
    // Reject unsupported runtime in retire_container_via_dactyl_driver
    let tag = workspace_ledger::ownership_tag_for_record(&rec);
    assert!(
        workspace_gc::retire_container_via_dactyl_driver("bogus-runtime", "ctr-1", tag, None)
            .is_err()
    );
}

struct MockPropodusRetirementTransport {
    read_response: Result<serde_json::Value, decapod::core::cloud_proof::CloudControlError>,
    recorded_writes: std::sync::Mutex<Vec<(String, serde_json::Value)>>,
}

impl decapod::core::cloud_proof::ProofControlTransport for MockPropodusRetirementTransport {
    fn write_control(
        &self,
        op_name: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, decapod::core::cloud_proof::CloudControlError> {
        self.recorded_writes
            .lock()
            .unwrap()
            .push((op_name.to_string(), payload.clone()));
        Ok(serde_json::json!({"state": "reclaimed"}))
    }

    fn read_control(
        &self,
        op_name: &str,
        _payload: &serde_json::Value,
    ) -> Result<serde_json::Value, decapod::core::cloud_proof::CloudControlError> {
        assert_eq!(op_name, workspace_gc::WORKSPACE_RETIREMENT_READ_OP);
        self.read_response.clone()
    }
}

#[test]
fn test_propodus_299_cloud_custody_retirement_contract_and_zero_sqlite() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("propodus-cloud-repo");
    fs::create_dir_all(&main_repo).unwrap();
    git(&main_repo, &["init", "-q", "-b", "master"]);
    git(&main_repo, &["config", "user.email", "test@example.com"]);
    git(&main_repo, &["config", "user.name", "Test Agent"]);
    fs::create_dir_all(main_repo.join(".decapod")).unwrap();
    fs::write(main_repo.join("README.md"), "cloud\n").unwrap();
    fs::write(
        main_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"cloud\"\nbase_branch = \"master\"\n",
    )
    .unwrap();
    git(&main_repo, &["add", "."]);
    git(&main_repo, &["commit", "-qm", "cloud init"]);

    let cloud_db = main_repo.join(".decapod/data/decapod.db");
    let wt = create_registered_worktree(&main_repo, "cloud-ret-1", "agent/cloud/ret-1");
    let custody_store = CloudCustodyStore::at(tmp.path().join("custody"));
    custody_store
        .save(
            &main_repo,
            &CloudCustodyRecord {
                version: 1,
                origin: "https://cloud.example".to_string(),
                project_id: "org_1/repo_1".to_string(),
                repository: None,
                task_id: "feat_ret1".to_string(),
                task_title: "Retire test".to_string(),
                native_task_version: 2,
                workspace_id: "ws_ret1".to_string(),
                worktree_path: wt.clone(),
                branch: "agent/cloud/ret-1".to_string(),
                actor: "test-agent".to_string(),
                custody_id: "cust_ret1".to_string(),
                pending_operation_id: None,
                pending_custody_id: None,
                pending_native_task_version: None,
                task_revision: Some(2),
                fencing_generation: Some(2),
                expires_at: None,
                invocation_id: None,
                container_expected: false,
                container_runtime: None,
                container_name: None,
                container_id: None,
            },
        )
        .unwrap();

    // 1. Remote unavailable -> strictly fail closed (cloud_state_unresolved)!
    let offline_transport = MockPropodusRetirementTransport {
        read_response: Err(decapod::core::cloud_proof::CloudControlError {
            http_status: Some(503),
            code: "service_unavailable".to_string(),
            detail: "offline".to_string(),
            kind: decapod::core::cloud_proof::CloudControlDenialKind::Unavailable,
        }),
        recorded_writes: std::sync::Mutex::new(Vec::new()),
    };
    let offline_resolver =
        workspace_gc::PropodusWorkspaceRetirementResolver::new(&offline_transport, "org_1/repo_1");
    let offline_report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: true,
            cloud_custody_store: Some(custody_store.clone()),
            ..Default::default()
        },
        None,
        Some(&offline_resolver),
    )
    .unwrap();
    assert!(wt.exists(), "offline Propodus #299 must fail closed");
    assert!(
        offline_report
            .skipped
            .iter()
            .any(|s| s.reason == "cloud_state_unresolved")
    );
    assert!(!cloud_db.exists());

    // 2. Unretired (blocked by active successor) -> preserved!
    let successor_transport = MockPropodusRetirementTransport {
        read_response: Ok(serde_json::json!({
            "version": 1,
            "items": [{
                "retirement_id": "11111111-2222-4333-8444-555555555555",
                "workspace_id": "ws_ret1",
                "task_id": "feat_ret1",
                "custody_id": "cust_ret1",
                "state": "reclaim_eligible",
                "eligibility_status": "blocked_successor_active",
                "fence_revoked": true,
                "record_version": 6
            }]
        })),
        recorded_writes: std::sync::Mutex::new(Vec::new()),
    };
    let successor_resolver = workspace_gc::PropodusWorkspaceRetirementResolver::new(
        &successor_transport,
        "org_1/repo_1",
    );
    let succ_report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: true,
            cloud_custody_store: Some(custody_store.clone()),
            ..Default::default()
        },
        None,
        Some(&successor_resolver),
    )
    .unwrap();
    assert!(
        wt.exists(),
        "successor_workstream_active must preserve checkout"
    );
    assert!(
        succ_report
            .skipped
            .iter()
            .any(|s| s.reason == "active_cloud_custody")
    );

    // 3. Verified reclaim_eligible + fence_revoked -> reclaims & records sanitized receipt!
    let eligible_transport = MockPropodusRetirementTransport {
        read_response: Ok(serde_json::json!({
            "version": 1,
            "items": [{
                "retirement_id": "11111111-2222-4333-8444-555555555555",
                "workspace_id": "ws_ret1",
                "task_id": "feat_ret1",
                "custody_id": "cust_ret1",
                "state": "reclaim_eligible",
                "eligibility_status": "eligible",
                "fence_revoked": true,
                "record_version": 6
            }]
        })),
        recorded_writes: std::sync::Mutex::new(Vec::new()),
    };
    let eligible_resolver =
        workspace_gc::PropodusWorkspaceRetirementResolver::new(&eligible_transport, "org_1/repo_1");
    let reclaimed_report = workspace_gc::run_gc_with_providers(
        &main_repo,
        &GcOptions {
            dry_run: false,
            force: false,
            cloud_custody_store: Some(custody_store),
            ..Default::default()
        },
        None,
        Some(&eligible_resolver),
    )
    .unwrap();
    assert!(
        !wt.exists(),
        "eligible Propodus #299 workspace must reclaim"
    );
    assert_eq!(reclaimed_report.reclaimed.len(), 1);
    assert!(
        reclaimed_report.reclaimed[0]
            .cleanup_effect_digest
            .is_some()
    );
    let writes = eligible_transport.recorded_writes.lock().unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, workspace_gc::WORKSPACE_RETIREMENT_CONTROL_OP);
    assert_eq!(writes[0].1["action"], "record_reclaim_receipt");
    assert_eq!(writes[0].1["expected_record_version"], 6);
    assert_eq!(writes[0].1["outcome"], "reclaimed");
    let write_json = serde_json::to_string(&writes[0].1).unwrap();
    assert!(
        !write_json.contains(tmp.path().to_str().unwrap()),
        "Propodus #299 receipt payload must contain zero raw host paths: {write_json}"
    );
    assert!(
        !cloud_db.exists(),
        "Propodus #299 Cloud GC must NEVER create shadow .decapod/data/decapod.db"
    );
}

#[test]
fn standalone_dry_run_requires_authenticated_merge_and_preserves_dirty_force() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    init_fixture_repo(&main_repo);
    git(
        &main_repo,
        &["remote", "add", "origin", "https://github.com/example/repo"],
    );
    let merged = git(&main_repo, &["rev-parse", "master"]);
    git(
        &main_repo,
        &["update-ref", "refs/remotes/origin/master", &merged],
    );
    let branch = "agent/stale-fixture";
    let clone = create_registered_clone(&main_repo, "clone-stale-fixture", branch);
    let options = GcOptions {
        dry_run: true,
        force: true,

        ..Default::default()
    };
    let unverified = workspace_gc::run_gc_with_providers(&main_repo, &options, None, None).unwrap();
    assert!(unverified.would_reclaim.is_empty(), "{unverified:?}");
    assert!(
        unverified
            .skipped
            .iter()
            .any(|item| item.reason == "merge_verification_unavailable"),
        "{unverified:?}"
    );

    let repo = workspace_ledger::canonical_repo_id(&main_repo);
    let provider = StubPrProvider {
        by_branch: HashMap::from([(
            branch.to_string(),
            Ok(Some(PrMetadata {
                repo: repo.clone(),
                number: 42,
                state: "MERGED".to_string(),
                merged: true,
                is_draft: false,
                head_oid: merged.clone(),
                head_repo: Some(repo),
                base_ref: "master".to_string(),
                merge_commit_oid: Some(merged),
                merged_at: Some("2026-12-04T00:00:00Z".to_string()),
                observation_digest: Some(format!("sha256:{}", "1".repeat(64))),
            })),
        )]),
    };
    let verified =
        workspace_gc::run_gc_with_providers(&main_repo, &options, Some(&provider), None).unwrap();
    assert_eq!(verified.would_reclaim.len(), 1, "{verified:?}");
    assert!(verified.reclaimed.is_empty());

    fs::write(clone.join("uncommitted.txt"), "keep this fixture file").unwrap();
    let dirty =
        workspace_gc::run_gc_with_providers(&main_repo, &options, Some(&provider), None).unwrap();
    assert!(dirty.would_reclaim.is_empty(), "{dirty:?}");
    assert!(
        dirty
            .skipped
            .iter()
            .any(|item| item.reason == "dirty_workspace"),
        "{dirty:?}"
    );
    assert_eq!(
        fs::read_to_string(clone.join("uncommitted.txt")).unwrap(),
        "keep this fixture file"
    );
}

#[test]
fn mixed_workspace_reconciliation_rotates_past_live_resources() {
    let temp = tempdir().unwrap();
    let repo = temp.path().join("workspace-convergence");
    init_fixture_repo(&repo);
    let config = repo.join(".decapod/config.toml");
    let mut config_text = fs::read_to_string(&config).unwrap();
    config_text.push_str("\n[workspace]\ngc_debounce_seconds = 0\n");
    fs::write(config, config_text).unwrap();
    git(&repo, &["add", ".decapod/config.toml"]);
    git(
        &repo,
        &[
            "commit",
            "-qm",
            "disable debounce in the disposable fixture",
        ],
    );

    let mut blocked = Vec::new();
    let oldest = std::time::UNIX_EPOCH + Duration::from_secs(60);
    for idx in 0..32 {
        let workspace = create_registered_worktree(
            &repo,
            &format!("blocked-{idx:03}"),
            &format!("agent/fixture/blocked-{idx:03}"),
        );
        fs::write(workspace.join("unique"), b"unpublished workspace data").unwrap();
        fs::File::open(&workspace)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(oldest))
            .unwrap();
        blocked.push(workspace);
    }
    let eligible = create_registered_worktree(&repo, "eligible", "agent/fixture/eligible");
    let eligible_location = eligible.canonicalize().unwrap();
    let storage_before = workspace_storage::measure_directory_bytes(&eligible).physical_bytes;
    assert!(storage_before > 0);
    let mut legacy = Vec::new();
    for idx in 0..80 {
        let workspace = repo.join(format!(".decapod/workspaces/legacy-{idx:03}"));
        fs::create_dir(&workspace).unwrap();
        fs::write(workspace.join("keep"), b"unverified legacy data").unwrap();
        legacy.push(workspace);
    }
    let mut live_scratch = Vec::new();
    for idx in 0..32 {
        let scratch = temp.path().join(format!("build-{idx:03}/compat-target"));
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("keep"), b"live compile output").unwrap();
        workspace_ledger::register_build_scratch_resource(
            &repo,
            &scratch,
            ToolKind::Cargo,
            Some(format!("live-build-{idx:03}")),
            None,
        )
        .unwrap();
        live_scratch.push(scratch);
    }

    let dry_run = workspace_gc::run_gc(
        &repo,
        &GcOptions {
            dry_run: true,
            include_scratch: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        dry_run
            .would_reclaim
            .iter()
            .any(|resource| resource.path.ends_with("/eligible"))
    );

    let first = workspace_gc::reconcile_bounded(&repo, "fixture.initial", false).unwrap();
    assert_eq!(first.evaluated_candidates, 32);
    assert!(first.budget_exhausted);
    assert!(first.remaining_candidates >= 113);
    assert!(first.reclaimed.is_empty());
    assert!(eligible.exists());

    let collector = workspace_lifecycle::acquire_named_lease(&repo, "workspace-gc-collector")
        .expect("hold an independent collector lease");
    assert!(
        workspace_gc::reconcile_bounded(&repo, "fixture.concurrent", false).is_err(),
        "another collector must preserve the current continuation"
    );
    assert!(eligible.exists());
    drop(collector);

    let mut passes = 0;
    while eligible.exists() && passes < 12 {
        let run = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .current_dir(&repo)
            .env("XDG_CONFIG_HOME", temp.path().join("machine"))
            .env("DECAPOD_AGENT_ID", "fixture-workspace-convergence")
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env_remove("DECAPOD_SESSION_PASSWORD")
            .args(["rpc", "--op", "agent.init", "--params", "{}"])
            .output()
            .unwrap();
        let response: serde_json::Value =
            serde_json::from_slice(&run.stdout).unwrap_or_else(|error| {
                panic!(
                    "agent.init returned invalid JSON: {error}; {}",
                    String::from_utf8_lossy(&run.stderr)
                )
            });
        assert!(run.status.success(), "{response}");
        assert_eq!(response["success"], true, "{response}");
        passes += 1;
    }

    assert!(
        !eligible.exists(),
        "ordinary client calls must reach the eligible later checkout"
    );
    assert_eq!(
        workspace_storage::measure_directory_bytes(&eligible).physical_bytes,
        0
    );
    assert!(
        blocked
            .iter()
            .all(|directory| directory.join("unique").is_file())
    );
    assert!(
        legacy
            .iter()
            .all(|directory| directory.join("keep").is_file())
    );
    assert!(
        live_scratch
            .iter()
            .all(|directory| directory.join("keep").is_file())
    );
    let record = workspace_ledger::list_resources(&repo)
        .unwrap()
        .into_iter()
        .find(|record| record.canonical_path == eligible_location)
        .expect("the reclaim receipt must outlive the checkout");
    assert_eq!(record.state, ManagedResourceState::Reclaimed);
    let receipt = record
        .reclaim_receipt
        .expect("persist the workspace reclaim receipt");
    assert!(receipt.physical_bytes_reclaimed > 0);
    assert!(receipt.cleanup_effect_receipt.is_some());
    eprintln!(
        "ordinary_passes={passes} checkout_bytes_before={storage_before} reclaimed_physical_bytes={} protected_linked={} protected_legacy={} protected_scratch={}",
        receipt.physical_bytes_reclaimed,
        blocked.len(),
        legacy.len(),
        live_scratch.len()
    );
}

#[test]
fn workspace_gc_reports_corrupt_cloud_inventory_before_evaluation() {
    use sha2::{Digest, Sha256};

    let temp = tempdir().unwrap();
    let repo = temp.path().join("cloud-inventory");
    fs::create_dir_all(repo.join(".decapod")).unwrap();
    git(&repo, &["init", "-q", "-b", "master"]);
    git(&repo, &["config", "user.email", "fixture@example.invalid"]);
    git(
        &repo,
        &["config", "user.name", "Disposable Workspace Fixture"],
    );
    fs::write(
        repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"cloud\"\nbase_branch = \"master\"\n",
    )
    .unwrap();
    git(&repo, &["add", ".decapod/config.toml"]);
    git(
        &repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "create disposable Cloud fixture",
        ],
    );
    let workspace = repo.join(".decapod/workspaces/legacy");
    fs::create_dir_all(&workspace).unwrap();
    fs::write(workspace.join("keep"), b"unverified workspace").unwrap();

    let machine = temp.path().join("machine");
    let hash = format!(
        "{:x}",
        Sha256::digest(repo.canonicalize().unwrap().as_os_str().as_encoded_bytes())
    );
    let ledger = machine
        .join("decapod/cloud-workspaces")
        .join(&hash[..24])
        .join("ledger");
    fs::create_dir_all(&ledger).unwrap();
    fs::write(ledger.join("incomplete.json"), b"{ incomplete").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .current_dir(&repo)
        .env("XDG_CONFIG_HOME", &machine)
        .env("DECAPOD_AGENT_ID", "fixture-corrupt-inventory")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .args(["workspace", "gc", "--dry-run", "--json"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(stderr.contains("WORKSPACE_LEDGER_UNAVAILABLE"), "{stderr}");
    assert!(workspace.join("keep").is_file());
    assert!(!repo.join(".decapod/data/decapod.db").exists());
}

#[test]
fn standalone_retirement_preserves_custom_refs_tag_objects_and_other_reflogs() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("repo");
    init_fixture_repo(&root);
    git(
        &root,
        &["remote", "add", "origin", "https://github.com/example/repo"],
    );
    let accepted = git(&root, &["rev-parse", "HEAD"]);
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    git(
        &root,
        &["update-ref", "refs/remotes/origin/master", &accepted],
    );
    let annotated_branch = "agent/fixture/unpublished-annotation";
    git(&root, &["tag", "-am", "retain annotation", "local-review"]);
    let annotated = create_registered_clone(&root, "unpublished-annotation", annotated_branch);
    git(&root, &["tag", "-d", "local-review"]);
    let reflog_branch = "agent/fixture/reflog-only";
    let reflog = create_registered_clone(&root, "reflog-only", reflog_branch);
    let custom_branch = "agent/fixture/custom-ref";
    let custom = create_registered_clone(&root, "custom-ref", custom_branch);
    let clean_branch = "agent/fixture/clean";
    let clean = create_registered_clone(&root, "clean", clean_branch);

    let external = git(
        &custom,
        &[
            "commit-tree",
            &tree,
            "-p",
            &accepted,
            "-m",
            "private custom ref",
        ],
    );
    git(&custom, &["update-ref", "refs/review/keep", &external]);

    let orphan = git(
        &reflog,
        &[
            "commit-tree",
            &tree,
            "-p",
            &accepted,
            "-m",
            "private branch history",
        ],
    );
    git(
        &reflog,
        &[
            "update-ref",
            "--create-reflog",
            "refs/heads/review-history",
            &orphan,
        ],
    );
    git(
        &reflog,
        &["update-ref", "refs/heads/review-history", &accepted],
    );
    assert_eq!(git(&reflog, &["rev-parse", "HEAD"]), accepted);
    assert_eq!(
        git(&reflog, &["rev-parse", "refs/heads/review-history@{1}"]),
        orphan
    );

    let repo = workspace_ledger::canonical_repo_id(&root);
    let provider = StubPrProvider {
        by_branch: [annotated_branch, reflog_branch, custom_branch, clean_branch]
            .into_iter()
            .map(|branch| {
                (
                    branch.to_string(),
                    Ok(Some(PrMetadata {
                        repo: repo.clone(),
                        number: 42,
                        state: "MERGED".into(),
                        merged: true,
                        is_draft: false,
                        head_oid: accepted.clone(),
                        head_repo: Some(repo.clone()),
                        base_ref: "master".into(),
                        merge_commit_oid: Some(accepted.clone()),
                        merged_at: Some("2026-12-03T00:00:00Z".into()),
                        observation_digest: Some(format!("sha256:{}", "1".repeat(64))),
                    })),
                )
            })
            .collect(),
    };
    let dry = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: true,
            ..Default::default()
        },
        Some(&provider),
        None,
    )
    .unwrap();
    assert_eq!(dry.would_reclaim.len(), 1, "{dry:?}");
    assert!(dry.would_reclaim[0].path.ends_with("/clean"));
    let applied = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: false,
            ..Default::default()
        },
        Some(&provider),
        None,
    )
    .unwrap();
    assert_eq!(applied.reclaimed.len(), 1, "{applied:?}");
    assert!(!clean.exists());
    assert_eq!(git(&custom, &["rev-parse", "refs/review/keep"]), external);
    assert_eq!(
        git(&reflog, &["rev-parse", "refs/heads/review-history@{1}"]),
        orphan
    );
    assert_eq!(
        git(&annotated, &["cat-file", "-t", "refs/tags/local-review"]),
        "tag"
    );
}

struct DelayedPrProvider {
    delay: Duration,
    by_branch: HashMap<String, Result<Option<PrMetadata>, String>>,
}

impl PrMergeProvider for DelayedPrProvider {
    fn lookup_pr(
        &self,
        _repo_slug: &str,
        branch: &str,
        _head_oid: &str,
    ) -> Result<Option<PrMetadata>, DecapodError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        match self.by_branch.get(branch) {
            Some(Ok(pr)) => Ok(pr.clone()),
            Some(Err(msg)) => Err(DecapodError::ValidationError(msg.clone())),
            None => Ok(None),
        }
    }
}

#[test]
fn final_slow_clone_is_preserved_and_can_retry_after_budget_expiry() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("repo");
    init_fixture_repo(&root);
    git(
        &root,
        &["remote", "add", "origin", "https://github.com/example/repo"],
    );
    let accepted = git(&root, &["rev-parse", "master"]);
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    git(
        &root,
        &["update-ref", "refs/remotes/origin/master", &accepted],
    );
    // Seed inherited lightweight and annotated tags so the clone mirrors a real
    // repository ref inventory during batched canonical ref comparison.
    for idx in 0..25 {
        git(
            &root,
            &["update-ref", &format!("refs/tags/v0.180.{idx}"), &accepted],
        );
    }
    git(
        &root,
        &[
            "-c",
            "tag.gpgsign=false",
            "tag",
            "-am",
            "annotated release tag",
            "v0.181.0",
        ],
    );

    let branch = "agent/fixture/slow-final";
    let clone = create_registered_clone(&root, "clone-slow-final", branch);
    let clone_canonical = clone.canonicalize().unwrap();
    let repo = workspace_ledger::canonical_repo_id(&root);
    let pr = PrMetadata {
        repo: repo.clone(),
        number: 2281,
        state: "MERGED".into(),
        merged: true,
        is_draft: false,
        head_oid: accepted.clone(),
        head_repo: Some(repo),
        base_ref: "master".into(),
        merge_commit_oid: Some(accepted.clone()),
        merged_at: Some("2026-12-08T00:00:00Z".into()),
        observation_digest: Some(format!("sha256:{}", "a".repeat(64))),
    };

    let slow_provider = DelayedPrProvider {
        delay: Duration::from_millis(120),
        by_branch: HashMap::from([(branch.to_string(), Ok(Some(pr.clone())))]),
    };

    // 1. Bounded dry-run exceeding max_wall_clock on the single final candidate
    //    must report budget_exhausted=true, remaining_candidates=1, and zero partial results.
    let dry = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: true,
            max_wall_clock: Some(Duration::from_millis(40)),
            ..Default::default()
        },
        Some(&slow_provider),
        None,
    )
    .unwrap();
    assert!(
        dry.budget_exhausted,
        "single slow candidate must report budget_exhausted=true: {dry:?}"
    );
    assert_eq!(dry.remaining_candidates, 1, "{dry:?}");
    assert_eq!(dry.evaluated_candidates, 0, "{dry:?}");
    assert!(dry.would_reclaim.is_empty(), "{dry:?}");
    assert!(dry.reclaimed.is_empty(), "{dry:?}");
    assert!(dry.skipped.is_empty(), "{dry:?}");
    assert_eq!(dry.physical_bytes_reclaimed, 0);
    assert_eq!(dry.apparent_bytes_reclaimed, 0);
    assert!(clone.exists());

    // 2. Bounded apply exceeding max_wall_clock must defer cleanup, preserve the clone,
    //    and leave its ledger state unmutated for safe retry.
    let deferred = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: false,
            max_wall_clock: Some(Duration::from_millis(40)),
            ..Default::default()
        },
        Some(&slow_provider),
        None,
    )
    .unwrap();
    assert!(
        deferred.budget_exhausted,
        "apply pass on single slow candidate must report budget_exhausted=true: {deferred:?}"
    );
    assert_eq!(deferred.remaining_candidates, 1, "{deferred:?}");
    assert_eq!(deferred.evaluated_candidates, 0, "{deferred:?}");
    assert!(deferred.reclaimed.is_empty(), "{deferred:?}");
    assert!(deferred.skipped.is_empty(), "{deferred:?}");
    assert_eq!(deferred.physical_bytes_reclaimed, 0);
    assert_eq!(deferred.apparent_bytes_reclaimed, 0);
    assert!(
        clone.exists(),
        "timed-out clone must remain preserved on disk"
    );
    let preserved_rec = workspace_ledger::list_resources(&root)
        .unwrap()
        .into_iter()
        .find(|r| r.canonical_path == clone_canonical)
        .expect("ledger record must remain present");
    assert_eq!(preserved_rec.state, ManagedResourceState::Active);
    assert!(preserved_rec.reclaim_receipt.is_none());

    // 3. Adding a unique local branch blocks reclamation on retry (preserving uniqueness checks).
    let unique_commit = git(
        &clone,
        &[
            "commit-tree",
            &tree,
            "-p",
            &accepted,
            "-m",
            "unique local branch work",
        ],
    );
    git(
        &clone,
        &[
            "update-ref",
            "refs/heads/unique-retry-guard",
            &unique_commit,
        ],
    );

    let fast_provider = DelayedPrProvider {
        delay: Duration::ZERO,
        by_branch: HashMap::from([(branch.to_string(), Ok(Some(pr)))]),
    };
    let blocked = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: false,
            max_wall_clock: Some(Duration::from_secs(10)),
            ..Default::default()
        },
        Some(&fast_provider),
        None,
    )
    .unwrap();
    assert!(!blocked.budget_exhausted, "{blocked:?}");
    assert_eq!(blocked.remaining_candidates, 0, "{blocked:?}");
    assert_eq!(blocked.evaluated_candidates, 1, "{blocked:?}");
    assert!(blocked.reclaimed.is_empty(), "{blocked:?}");
    assert!(
        blocked
            .skipped
            .iter()
            .any(|s| s.reason == "extra_local_refs"),
        "unique local ref must block reclamation on retry: {blocked:?}"
    );
    assert!(clone.exists());

    // 4. Removing the unique ref lets the retry reclaim the exact clone with a receipt,
    //    while preserving the canonical checkout.
    git(
        &clone,
        &["update-ref", "-d", "refs/heads/unique-retry-guard"],
    );
    let reclaimed = workspace_gc::run_gc_with_providers(
        &root,
        &GcOptions {
            dry_run: false,
            max_wall_clock: Some(Duration::from_secs(10)),
            ..Default::default()
        },
        Some(&fast_provider),
        None,
    )
    .unwrap();
    assert!(!reclaimed.budget_exhausted, "{reclaimed:?}");
    assert_eq!(reclaimed.remaining_candidates, 0, "{reclaimed:?}");
    assert_eq!(reclaimed.evaluated_candidates, 1, "{reclaimed:?}");
    assert_eq!(reclaimed.reclaimed.len(), 1, "{reclaimed:?}");
    assert!(reclaimed.reclaimed[0].receipt_id.is_some());
    assert!(reclaimed.reclaimed[0].cleanup_effect_digest.is_some());
    assert!(reclaimed.physical_bytes_reclaimed > 0);
    assert!(
        !clone.exists(),
        "eligible retry must reclaim the exact clone"
    );
    assert!(
        root.join("README.md").is_file(),
        "canonical checkout must be preserved"
    );
    assert!(
        root.join(".decapod/data/decapod.db").is_file(),
        "canonical ledger must be preserved"
    );

    let final_rec = workspace_ledger::list_resources(&root)
        .unwrap()
        .into_iter()
        .find(|r| r.canonical_path == clone_canonical)
        .expect("reclaimed ledger record must remain queryable");
    assert_eq!(final_rec.state, ManagedResourceState::Reclaimed);
    let receipt = final_rec
        .reclaim_receipt
        .expect("reclaim receipt must be persisted");
    assert!(receipt.physical_bytes_reclaimed > 0);
    receipt
        .cleanup_effect_receipt
        .expect("cleanup effect receipt must be sealed")
        .validate()
        .expect("cleanup effect receipt must validate");
}

#[test]
fn expired_budget_defers_single_scratch_candidate_and_recovers_on_retry() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("repo");
    init_fixture_repo(&root);

    let scratch = temp.path().join("scratch-budget-2281");
    fs::create_dir_all(&scratch).unwrap();
    fs::write(scratch.join("artifact.rlib"), vec![0x55u8; 64 * 1024]).unwrap();
    let mut rec = workspace_ledger::register_build_scratch_resource(
        &root,
        &scratch,
        ToolKind::Cargo,
        Some("bugs_2281_scratch".to_string()),
        None,
    )
    .unwrap();
    rec.owner.owner_pid = Some(999_999);
    workspace_ledger::register_resource(&root, rec).unwrap();

    // Zero wall-clock budget defers the single scratch candidate with no partial totals or deletion.
    let deferred = workspace_gc::run_gc(
        &root,
        &GcOptions {
            dry_run: false,
            include_scratch: true,
            max_wall_clock: Some(Duration::ZERO),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(deferred.budget_exhausted, "{deferred:?}");
    assert_eq!(deferred.remaining_candidates, 1, "{deferred:?}");
    assert_eq!(deferred.evaluated_candidates, 0, "{deferred:?}");
    assert!(deferred.reclaimed.is_empty(), "{deferred:?}");
    assert_eq!(deferred.physical_bytes_reclaimed, 0);
    assert!(scratch.exists(), "deferred scratch must remain intact");

    // Subsequent pass with budget reclaims cleanly.
    let reclaimed = workspace_gc::run_gc(
        &root,
        &GcOptions {
            dry_run: false,
            include_scratch: true,
            max_wall_clock: Some(Duration::from_secs(10)),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!reclaimed.budget_exhausted, "{reclaimed:?}");
    assert_eq!(reclaimed.remaining_candidates, 0, "{reclaimed:?}");
    assert_eq!(reclaimed.reclaimed.len(), 1, "{reclaimed:?}");
    assert!(!scratch.exists(), "eligible retry must reclaim scratch");
}
