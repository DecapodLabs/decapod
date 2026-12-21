//! Integration and regression tests for:
//! - DecapodLabs/decapod#2611: recovery checkpoint container mount/allowlist coverage
//! - DecapodLabs/decapod#2616: daemonless pushed-work recovery without duplicate publication

use decapod::core::container_custody_proof::{
    ContainerMountObservation, ObservedContainerState,
    RECOVERY_CHECKPOINT_CONTAINER_COVERAGE_SCHEMA_VERSION,
    RecoveryCheckpointContainerCoverageVerdict, RecoveryCheckpointContainerPolicy,
    evaluate_recovery_checkpoint_container_coverage,
};
use decapod::core::pushed_work_recovery::{
    BlobChange, BlobChangeKind, BranchValidationState, DeliveryDisposition, DeliveryGateFailure,
    ForgePrState, ForgePullRequestState, LivePublicationRecheck, LiveTaskClaim,
    PUSHED_WORK_RECOVERY_SCHEMA_VERSION, PublicationReceiptRecord, PublicationReceiptStatus,
    PushedWorkRecoveryRequest, RecoveryActionKind, RemoteBranchHead, ResumedPublicationOutcome,
    compare_change_sets, extract_git_branch_change_set, reconcile_pushed_work,
    resume_authorized_publications,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

// ============================================================================
// #2611: Recovery checkpoint container coverage & fail-closed mount boundaries
// ============================================================================

fn confined_bind(source: &str, dest: &str) -> ContainerMountObservation {
    ContainerMountObservation {
        mount_type: "bind".to_string(),
        source: source.to_string(),
        destination: dest.to_string(),
        read_only: false,
    }
}

#[test]
fn recovery_checkpoint_2611_single_running_container_admits_partial_allowlist_coverage() {
    // Reproduces the exact #2611 homelab failure mode: allowlist lists many services
    // (sonarr, transmission, tang, etc.), but only one container is currently running.
    let policy = RecoveryCheckpointContainerPolicy::for_allowlist(
        ["decapod-work", "sonarr", "transmission", "tang", "radarr"],
        vec!["/srv/homelab".to_string()],
    );
    let observed = vec![ObservedContainerState {
        name: "decapod-work".to_string(),
        container_id: "ctr-decapod-work-01".to_string(),
        running: true,
        mounts: vec![confined_bind("/srv/homelab/work", "/workspace")],
    }];

    let report = evaluate_recovery_checkpoint_container_coverage(&policy, &observed);
    assert_eq!(
        report.schema_version,
        RECOVERY_CHECKPOINT_CONTAINER_COVERAGE_SCHEMA_VERSION
    );
    assert_eq!(
        report.verdict,
        RecoveryCheckpointContainerCoverageVerdict::PartialAllowlistCoverageVerified
    );
    assert!(report.checkpoint_admitted);
    assert!(report.blockers.is_empty());
    assert_eq!(
        report.verified_running_containers,
        vec!["decapod-work".to_string()]
    );
    assert_eq!(
        report.absent_optional_allowlisted_containers,
        vec![
            "radarr".to_string(),
            "sonarr".to_string(),
            "tang".to_string(),
            "transmission".to_string(),
        ]
    );
    assert!(report.missing_required_containers.is_empty());
    assert!(report.unallowlisted_running_containers.is_empty());
    assert!(report.mount_violations.is_empty());
}

#[test]
fn recovery_checkpoint_2611_full_coverage_when_all_allowlisted_containers_running() {
    let policy = RecoveryCheckpointContainerPolicy::for_allowlist(
        ["decapod-work", "tang"],
        vec!["/srv/homelab".to_string()],
    );
    let observed = vec![
        ObservedContainerState {
            name: "decapod-work".to_string(),
            container_id: "ctr-1".to_string(),
            running: true,
            mounts: vec![confined_bind("/srv/homelab/work", "/workspace")],
        },
        ObservedContainerState {
            name: "tang".to_string(),
            container_id: "ctr-2".to_string(),
            running: true,
            mounts: vec![confined_bind("/srv/homelab/tang", "/var/db/tang")],
        },
    ];

    let report = evaluate_recovery_checkpoint_container_coverage(&policy, &observed);
    assert_eq!(
        report.verdict,
        RecoveryCheckpointContainerCoverageVerdict::FullCoverageVerified
    );
    assert!(report.checkpoint_admitted);
    assert!(report.absent_optional_allowlisted_containers.is_empty());
    assert_eq!(
        report.verified_running_containers,
        vec!["decapod-work".to_string(), "tang".to_string()]
    );
}

#[test]
fn recovery_checkpoint_2611_preserves_fail_closed_security_boundaries() {
    let policy = RecoveryCheckpointContainerPolicy::for_allowlist(
        ["decapod-work", "sonarr", "tang"],
        vec!["/srv/homelab".to_string()],
    )
    .with_required_containers(["decapod-work"]);

    // 1. Unallowlisted running container fails closed.
    let unallowlisted = vec![
        ObservedContainerState {
            name: "decapod-work".to_string(),
            container_id: "ctr-1".to_string(),
            running: true,
            mounts: vec![confined_bind("/srv/homelab/work", "/workspace")],
        },
        ObservedContainerState {
            name: "rogue-shell".to_string(),
            container_id: "ctr-rogue".to_string(),
            running: true,
            mounts: vec![confined_bind("/srv/homelab/work", "/workspace")],
        },
    ];
    let r1 = evaluate_recovery_checkpoint_container_coverage(&policy, &unallowlisted);
    assert_eq!(
        r1.verdict,
        RecoveryCheckpointContainerCoverageVerdict::FailedClosed
    );
    assert!(!r1.checkpoint_admitted);
    assert_eq!(
        r1.unallowlisted_running_containers,
        vec!["rogue-shell".to_string()]
    );
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "UNALLOWLISTED_CONTAINER_RUNNING:rogue-shell")
    );

    // 2. Mount outside allowed root, sibling prefix spoof, or parent traversal fails closed.
    for bad_source in [
        "/etc/shadow",
        "/srv/homelab_evil/work",
        "/srv/homelab/../../etc/passwd",
        "relative/path",
    ] {
        let bad_mount = vec![ObservedContainerState {
            name: "decapod-work".to_string(),
            container_id: "ctr-1".to_string(),
            running: true,
            mounts: vec![confined_bind(bad_source, "/workspace")],
        }];
        let r = evaluate_recovery_checkpoint_container_coverage(&policy, &bad_mount);
        assert_eq!(
            r.verdict,
            RecoveryCheckpointContainerCoverageVerdict::FailedClosed,
            "bad mount source '{bad_source}' must fail closed"
        );
        assert!(!r.checkpoint_admitted);
        assert!(!r.mount_violations.is_empty());
    }

    // 3. Explicitly required container missing fails closed.
    let missing_required_policy = RecoveryCheckpointContainerPolicy::for_allowlist(
        ["decapod-work", "sonarr", "tang"],
        vec!["/srv/homelab".to_string()],
    )
    .with_required_containers(["decapod-work", "tang"]);
    let only_work = vec![ObservedContainerState {
        name: "decapod-work".to_string(),
        container_id: "ctr-1".to_string(),
        running: true,
        mounts: vec![confined_bind("/srv/homelab/work", "/workspace")],
    }];
    let r3 = evaluate_recovery_checkpoint_container_coverage(&missing_required_policy, &only_work);
    assert_eq!(
        r3.verdict,
        RecoveryCheckpointContainerCoverageVerdict::FailedClosed
    );
    assert!(!r3.checkpoint_admitted);
    assert_eq!(r3.missing_required_containers, vec!["tang".to_string()]);
    assert!(
        r3.blockers
            .iter()
            .any(|b| b == "REQUIRED_CONTAINERS_NOT_FOUND:tang")
    );

    // 4. Zero running allowlisted containers fails closed (even when all are optional).
    let optional_only = RecoveryCheckpointContainerPolicy::for_allowlist(
        ["sonarr", "transmission", "tang"],
        vec!["/srv/homelab".to_string()],
    );
    let stopped_only = vec![ObservedContainerState {
        name: "sonarr".to_string(),
        container_id: "ctr-stopped".to_string(),
        running: false,
        mounts: vec![confined_bind("/srv/homelab/sonarr", "/config")],
    }];
    let r4 = evaluate_recovery_checkpoint_container_coverage(&optional_only, &stopped_only);
    assert_eq!(
        r4.verdict,
        RecoveryCheckpointContainerCoverageVerdict::FailedClosed
    );
    assert!(!r4.checkpoint_admitted);
    assert!(
        r4.blockers
            .iter()
            .any(|b| b == "NO_RUNNING_ALLOWLISTED_CONTAINERS")
    );
}

// ============================================================================
// #2616: Recover pushed work without PRs and without duplicate publication
// ============================================================================

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .expect("git command should start");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf8 git stdout")
        .trim()
        .to_string()
}

fn write_file(repo: &Path, rel: &str, content: &str) {
    let full = repo.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(full, content).unwrap();
}

fn init_test_repo() -> TempDir {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q", "-b", "master"]);
    git(dir.path(), &["config", "user.name", "Test Agent"]);
    git(
        dir.path(),
        &["config", "user.email", "agent@example.invalid"],
    );
    write_file(dir.path(), "README.md", "# Decapod\nInitial docs.\n");
    write_file(dir.path(), "src/lib.rs", "pub fn init() {}\n");
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-qm", "chore: initial base"]);
    dir
}

#[test]
fn pushed_work_2616_duplicate_readme_branches_on_differing_bases_plus_unrelated_feature() {
    let repo = init_test_repo();
    let base_v1 = git(repo.path(), &["rev-parse", "master"]);

    // Branch A: README documentation edit + governance artifacts from base_v1.
    git(
        repo.path(),
        &["checkout", "-qb", "agent/peer-a/docs-readme"],
    );
    write_file(
        repo.path(),
        "README.md",
        "# Decapod\nUpdated documentation section.\n",
    );
    write_file(
        repo.path(),
        ".decapod/governance.json",
        "{\"checkpoint\":\"chk-a\"}\n",
    );
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &["commit", "-qm", "docs: update README (peer-a)"],
    );

    // Advance master to base_v2 with an unrelated commit.
    git(repo.path(), &["checkout", "-q", "master"]);
    write_file(repo.path(), "CHANGELOG.md", "## v0.196.4\n");
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &["commit", "-qm", "chore: advance master to v2"],
    );
    let base_v2 = git(repo.path(), &["rev-parse", "master"]);
    assert_ne!(base_v1, base_v2);

    // Branch B: Peer pushes identical README change from base_v2 with DIFFERENT governance artifact.
    git(
        repo.path(),
        &["checkout", "-qb", "agent/peer-b/docs-readme-dup"],
    );
    write_file(
        repo.path(),
        "README.md",
        "# Decapod\nUpdated documentation section.\n",
    );
    write_file(
        repo.path(),
        ".decapod/governance.json",
        "{\"checkpoint\":\"chk-b-different\"}\n",
    );
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &["commit", "-qm", "docs: update README (peer-b)"],
    );

    // Branch C: Unrelated feature branch from base_v2.
    git(repo.path(), &["checkout", "-q", "master"]);
    git(
        repo.path(),
        &["checkout", "-qb", "agent/actor/feat-unrelated"],
    );
    write_file(
        repo.path(),
        "src/feature.rs",
        "pub fn unrelated_feature() -> bool { true }\n",
    );
    write_file(
        repo.path(),
        ".decapod/governance.json",
        "{\"checkpoint\":\"chk-feat\"}\n",
    );
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &["commit", "-qm", "feat: add unrelated feature"],
    );

    let cs_a = extract_git_branch_change_set(repo.path(), "master", "agent/peer-a/docs-readme")
        .expect("extract branch A");
    let cs_b = extract_git_branch_change_set(repo.path(), "master", "agent/peer-b/docs-readme-dup")
        .expect("extract branch B");
    let cs_feat =
        extract_git_branch_change_set(repo.path(), "master", "agent/actor/feat-unrelated")
            .expect("extract feature branch");

    // Verify exact content comparison handles differing bases and governance artifacts.
    let cmp = compare_change_sets(
        &cs_a.merge_base_sha,
        &cs_a.full_change_set,
        &cs_b.merge_base_sha,
        &cs_b.full_change_set,
    );
    assert!(cmp.substantive_identical);
    assert!(!cmp.full_changeset_identical);
    assert!(cmp.governance_artifacts_differ);
    assert!(cmp.bases_differ);
    assert!(cmp.differing_substantive_paths.is_empty());
    assert_eq!(
        cmp.differing_governance_paths,
        vec![".decapod/governance.json".to_string()]
    );

    let req = PushedWorkRecoveryRequest {
        acting_agent_id: "agent-recovery".to_string(),
        base_branch: "master".to_string(),
        current_base_sha: base_v2.clone(),
        live_claims: vec![],
        remote_heads: vec![
            RemoteBranchHead {
                branch: cs_a.branch_ref.clone(),
                head_sha: cs_a.head_sha.clone(),
                base_sha: cs_a.merge_base_sha.clone(),
                tree_oid: Some(cs_a.tree_oid.clone()),
                task_id: Some("docs_a".to_string()),
                full_change_set: cs_a.full_change_set.clone(),
                has_signed_history: true,
                push_banner_observed: true,
                validation_state: BranchValidationState::Unvalidated,
                gate_failures: vec![],
            },
            RemoteBranchHead {
                branch: cs_b.branch_ref.clone(),
                head_sha: cs_b.head_sha.clone(),
                base_sha: cs_b.merge_base_sha.clone(),
                tree_oid: Some(cs_b.tree_oid.clone()),
                task_id: Some("docs_b".to_string()),
                full_change_set: cs_b.full_change_set.clone(),
                has_signed_history: true,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: cs_b.head_sha.clone(),
                    validated_base_sha: base_v2.clone(),
                    receipt_id: "rcpt-docs-b".to_string(),
                },
                gate_failures: vec![],
            },
            RemoteBranchHead {
                branch: cs_feat.branch_ref.clone(),
                head_sha: cs_feat.head_sha.clone(),
                base_sha: cs_feat.merge_base_sha.clone(),
                tree_oid: Some(cs_feat.tree_oid.clone()),
                task_id: Some("feat_c".to_string()),
                full_change_set: cs_feat.full_change_set.clone(),
                has_signed_history: true,
                push_banner_observed: false,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: cs_feat.head_sha.clone(),
                    validated_base_sha: base_v2.clone(),
                    receipt_id: "rcpt-feat-c".to_string(),
                },
                gate_failures: vec![],
            },
        ],
        pull_requests: vec![],
        publication_receipts: vec![],
    };

    let plan = reconcile_pushed_work(&req);
    assert_eq!(plan.schema_version, PUSHED_WORK_RECOVERY_SCHEMA_VERSION);
    assert!(plan.daemonless);
    assert!(!plan.bypass_used);

    // Strictly ONE README branch + the unrelated feature branch are actionable.
    assert_eq!(
        plan.actionable_branches,
        vec![
            "agent/actor/feat-unrelated".to_string(),
            "agent/peer-b/docs-readme-dup".to_string(),
        ]
    );

    // Duplicate README branch A is AlreadyRepresented and NEVER authorizes merge/close/delete.
    let entry_a = plan
        .entries
        .iter()
        .find(|e| e.branch == "agent/peer-a/docs-readme")
        .unwrap();
    assert_eq!(entry_a.disposition, DeliveryDisposition::AlreadyRepresented);
    assert_eq!(
        entry_a.action,
        RecoveryActionKind::SuppressDuplicatePublication
    );
    assert_eq!(
        entry_a.represented_by_branch.as_deref(),
        Some("agent/peer-b/docs-readme-dup")
    );
    assert!(!entry_a.authorizes_branch_deletion);
    assert!(!entry_a.authorizes_pr_close);
    assert!(!entry_a.authorizes_auto_merge);
    assert!(!entry_a.readiness_inferred_from_push_banner);
    assert!(entry_a.preserves_signed_history);

    // Resume publications: require strictly 1 publication per intended change (2 total).
    let mut published_branches = Vec::new();
    let mut next_pr = 100u64;
    let outcomes = resume_authorized_publications(
        &plan,
        &mut |branch| {
            let (head, full) = if branch == cs_b.branch_ref {
                (cs_b.head_sha.clone(), cs_b.full_change_set.clone())
            } else {
                (cs_feat.head_sha.clone(), cs_feat.full_change_set.clone())
            };
            Ok(LivePublicationRecheck {
                current_head_sha: Some(head),
                current_base_sha: base_v2.clone(),
                full_change_set: full,
                existing_open_prs: vec![],
                existing_merged_prs: vec![],
            })
        },
        &mut |branch, _head, _base| {
            next_pr += 1;
            published_branches.push(branch.to_string());
            Ok((
                next_pr,
                format!("https://github.com/org/repo/pull/{next_pr}"),
            ))
        },
    );

    assert_eq!(published_branches.len(), 2);
    assert!(
        outcomes
            .iter()
            .all(|o| matches!(o, ResumedPublicationOutcome::Published { .. }))
    );
}

#[test]
fn pushed_work_2616_concurrent_pr_creation_reuses_and_suppresses_duplicates() {
    let base_sha = "1".repeat(40);
    let head_a = "a".repeat(40);
    let head_b = "b".repeat(40);
    let mut readme_change = BTreeMap::new();
    readme_change.insert(
        "README.md".to_string(),
        BlobChange::from_bytes(BlobChangeKind::Modified, b"concurrent readme"),
    );

    let req = PushedWorkRecoveryRequest {
        acting_agent_id: "agent-recovery".to_string(),
        base_branch: "master".to_string(),
        current_base_sha: base_sha.clone(),
        live_claims: vec![],
        remote_heads: vec![
            RemoteBranchHead {
                branch: "agent/a/readme".to_string(),
                head_sha: head_a.clone(),
                base_sha: base_sha.clone(),
                tree_oid: None,
                task_id: Some("docs_1".to_string()),
                full_change_set: readme_change.clone(),
                has_signed_history: false,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: head_a.clone(),
                    validated_base_sha: base_sha.clone(),
                    receipt_id: "r1".to_string(),
                },
                gate_failures: vec![],
            },
            RemoteBranchHead {
                branch: "agent/b/feature".to_string(),
                head_sha: head_b.clone(),
                base_sha: base_sha.clone(),
                tree_oid: None,
                task_id: Some("feat_2".to_string()),
                full_change_set: BTreeMap::from([(
                    "src/feat.rs".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"pub fn x() {}"),
                )]),
                has_signed_history: false,
                push_banner_observed: false,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: head_b.clone(),
                    validated_base_sha: base_sha.clone(),
                    receipt_id: "r2".to_string(),
                },
                gate_failures: vec![],
            },
        ],
        pull_requests: vec![],
        publication_receipts: vec![],
    };

    let plan = reconcile_pushed_work(&req);
    assert_eq!(plan.actionable_branches.len(), 2);

    // Between reconciliation and publish, a peer concurrently opens PR #77 for the exact same
    // README change on another branch, AND PR #88 for `agent/b/feature`.
    let mut publish_calls = 0usize;
    let outcomes = resume_authorized_publications(
        &plan,
        &mut |branch| {
            if branch == "agent/a/readme" {
                Ok(LivePublicationRecheck {
                    current_head_sha: Some(head_a.clone()),
                    current_base_sha: base_sha.clone(),
                    full_change_set: readme_change.clone(),
                    existing_open_prs: vec![ForgePullRequestState {
                        number: 77,
                        url: "https://github.com/org/repo/pull/77".to_string(),
                        state: ForgePrState::Open,
                        head_branch: "agent/peer-race/readme".to_string(),
                        head_sha: "c".repeat(40),
                        base_branch: "master".to_string(),
                        base_sha: base_sha.clone(),
                        merge_commit_sha: None,
                        post_merge_verified: false,
                        full_change_set: readme_change.clone(),
                    }],
                    existing_merged_prs: vec![],
                })
            } else {
                Ok(LivePublicationRecheck {
                    current_head_sha: Some(head_b.clone()),
                    current_base_sha: base_sha.clone(),
                    full_change_set: BTreeMap::from([(
                        "src/feat.rs".to_string(),
                        BlobChange::from_bytes(BlobChangeKind::Added, b"pub fn x() {}"),
                    )]),
                    existing_open_prs: vec![ForgePullRequestState {
                        number: 88,
                        url: "https://github.com/org/repo/pull/88".to_string(),
                        state: ForgePrState::Open,
                        head_branch: "agent/b/feature".to_string(),
                        head_sha: head_b.clone(),
                        base_branch: "master".to_string(),
                        base_sha: base_sha.clone(),
                        merge_commit_sha: None,
                        post_merge_verified: false,
                        full_change_set: BTreeMap::new(),
                    }],
                    existing_merged_prs: vec![],
                })
            }
        },
        &mut |_branch, _head, _base| {
            publish_calls += 1;
            Ok((999, "https://github.com/org/repo/pull/999".to_string()))
        },
    );

    assert_eq!(
        publish_calls, 0,
        "concurrent PRs must never create duplicates"
    );
    assert!(
        outcomes.contains(&ResumedPublicationOutcome::SuppressedConcurrentDuplicate {
            branch: "agent/a/readme".to_string(),
            represented_by_pr: 77,
        })
    );
    assert!(
        outcomes.contains(&ResumedPublicationOutcome::ReusedExistingPr {
            branch: "agent/b/feature".to_string(),
            pr_number: 88,
            pr_url: "https://github.com/org/repo/pull/88".to_string(),
        })
    );
}

#[test]
fn pushed_work_2616_stale_validation_base_movement_push_banner_and_scoped_gate_isolation() {
    let base_old = "1".repeat(40);
    let base_cur = "2".repeat(40);
    let base_moved_live = "3".repeat(40);

    let req = PushedWorkRecoveryRequest {
        acting_agent_id: "agent-recovery".to_string(),
        base_branch: "master".to_string(),
        current_base_sha: base_cur.clone(),
        live_claims: vec![LiveTaskClaim {
            task_id: "task_foreign".to_string(),
            owner_agent_id: "peer-active-owner".to_string(),
            branch: "agent/peer/active-owned".to_string(),
            lease_active: true,
            lease_expires_at: Some(9_999_999_999),
            signed_history_required: true,
        }],
        remote_heads: vec![
            // 1. Push banner observed, unvalidated -> Unpublished (never ready!).
            RemoteBranchHead {
                branch: "agent/x/push-banner-only".to_string(),
                head_sha: "a".repeat(40),
                base_sha: base_cur.clone(),
                tree_oid: None,
                task_id: Some("task_banner".to_string()),
                full_change_set: BTreeMap::from([(
                    "docs/a.md".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"a"),
                )]),
                has_signed_history: false,
                push_banner_observed: true,
                validation_state: BranchValidationState::Unvalidated,
                gate_failures: vec![],
            },
            // 2. Stale validation (old base) -> Blocked with owner/reason/retry_condition.
            RemoteBranchHead {
                branch: "agent/x/stale-base".to_string(),
                head_sha: "b".repeat(40),
                base_sha: base_old.clone(),
                tree_oid: None,
                task_id: Some("task_stale".to_string()),
                full_change_set: BTreeMap::from([(
                    "docs/b.md".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"b"),
                )]),
                has_signed_history: false,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "b".repeat(40),
                    validated_base_sha: base_old.clone(),
                    receipt_id: "rcpt-stale".to_string(),
                },
                gate_failures: vec![],
            },
            // 3. Single failed gate -> Blocked, scoped strictly to this branch.
            RemoteBranchHead {
                branch: "agent/x/failed-gate".to_string(),
                head_sha: "c".repeat(40),
                base_sha: base_cur.clone(),
                tree_oid: None,
                task_id: Some("task_failed".to_string()),
                full_change_set: BTreeMap::from([(
                    "src/c.rs".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"c"),
                )]),
                has_signed_history: false,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "c".repeat(40),
                    validated_base_sha: base_cur.clone(),
                    receipt_id: "rcpt-c".to_string(),
                },
                gate_failures: vec![DeliveryGateFailure {
                    gate_code: "CI_TEST_FAILED".to_string(),
                    reason: "integration test failed on branch c".to_string(),
                    retry_condition: "Fix failing test and rerun decapod validate".to_string(),
                }],
            },
            // 4. Active foreign owner -> Blocked with ACTIVE_OWNER_CONFLICT.
            RemoteBranchHead {
                branch: "agent/peer/active-owned".to_string(),
                head_sha: "d".repeat(40),
                base_sha: base_cur.clone(),
                tree_oid: None,
                task_id: Some("task_foreign".to_string()),
                full_change_set: BTreeMap::from([(
                    "src/d.rs".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"d"),
                )]),
                has_signed_history: true,
                push_banner_observed: false,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "d".repeat(40),
                    validated_base_sha: base_cur.clone(),
                    receipt_id: "rcpt-d".to_string(),
                },
                gate_failures: vec![],
            },
            // 5. Independent validated branch whose live base moves at recheck.
            RemoteBranchHead {
                branch: "agent/x/base-moves-live".to_string(),
                head_sha: "e".repeat(40),
                base_sha: base_cur.clone(),
                tree_oid: None,
                task_id: Some("task_e".to_string()),
                full_change_set: BTreeMap::from([(
                    "src/e.rs".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"e"),
                )]),
                has_signed_history: false,
                push_banner_observed: false,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "e".repeat(40),
                    validated_base_sha: base_cur.clone(),
                    receipt_id: "rcpt-e".to_string(),
                },
                gate_failures: vec![],
            },
            // 6. Independent healthy branch -> MUST still proceed and publish!
            RemoteBranchHead {
                branch: "agent/x/healthy-independent".to_string(),
                head_sha: "f".repeat(40),
                base_sha: base_cur.clone(),
                tree_oid: None,
                task_id: Some("task_f".to_string()),
                full_change_set: BTreeMap::from([(
                    "src/f.rs".to_string(),
                    BlobChange::from_bytes(BlobChangeKind::Added, b"f"),
                )]),
                has_signed_history: false,
                push_banner_observed: false,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "f".repeat(40),
                    validated_base_sha: base_cur.clone(),
                    receipt_id: "rcpt-f".to_string(),
                },
                gate_failures: vec![],
            },
        ],
        pull_requests: vec![],
        publication_receipts: vec![PublicationReceiptRecord {
            receipt_id: "rcpt-f".to_string(),
            branch: "agent/x/healthy-independent".to_string(),
            head_sha: "f".repeat(40),
            base_sha: base_cur.clone(),
            pr_number: None,
            pr_url: None,
            status: PublicationReceiptStatus::Incomplete,
        }],
    };

    let plan = reconcile_pushed_work(&req);
    let by_branch = |name: &str| plan.entries.iter().find(|e| e.branch == name).unwrap();

    assert_eq!(
        by_branch("agent/x/push-banner-only").disposition,
        DeliveryDisposition::Unpublished
    );
    assert!(!by_branch("agent/x/push-banner-only").readiness_inferred_from_push_banner);

    assert_eq!(
        by_branch("agent/x/stale-base")
            .blocked_record
            .as_ref()
            .unwrap()
            .gate_code,
        "STALE_VALIDATION_BASE_MOVED"
    );
    assert_eq!(
        by_branch("agent/x/failed-gate")
            .blocked_record
            .as_ref()
            .unwrap()
            .gate_code,
        "CI_TEST_FAILED"
    );
    let foreign = by_branch("agent/peer/active-owned")
        .blocked_record
        .as_ref()
        .unwrap();
    assert_eq!(foreign.gate_code, "ACTIVE_OWNER_CONFLICT");
    assert_eq!(foreign.owner, "peer-active-owner");

    // Live resumption: `base-moves-live` is blocked on recheck, while `healthy-independent` publishes!
    let outcomes = resume_authorized_publications(
        &plan,
        &mut |branch| {
            if branch == "agent/x/base-moves-live" {
                Ok(LivePublicationRecheck {
                    current_head_sha: Some("e".repeat(40)),
                    current_base_sha: base_moved_live.clone(),
                    full_change_set: BTreeMap::new(),
                    existing_open_prs: vec![],
                    existing_merged_prs: vec![],
                })
            } else {
                Ok(LivePublicationRecheck {
                    current_head_sha: Some("f".repeat(40)),
                    current_base_sha: base_cur.clone(),
                    full_change_set: BTreeMap::from([(
                        "src/f.rs".to_string(),
                        BlobChange::from_bytes(BlobChangeKind::Added, b"f"),
                    )]),
                    existing_open_prs: vec![],
                    existing_merged_prs: vec![],
                })
            }
        },
        &mut |branch, _head, _base| {
            assert_eq!(branch, "agent/x/healthy-independent");
            Ok((201, "https://github.com/org/repo/pull/201".to_string()))
        },
    );

    assert!(outcomes.iter().any(|o| matches!(
        o,
        ResumedPublicationOutcome::BlockedOnRecheck { record }
        if record.branch == "agent/x/base-moves-live" && record.gate_code == "BASE_MOVED_BEFORE_PUBLICATION"
    )));
    assert!(outcomes.contains(&ResumedPublicationOutcome::Published {
        branch: "agent/x/healthy-independent".to_string(),
        pr_number: 201,
        pr_url: "https://github.com/org/repo/pull/201".to_string(),
    }));
}

#[test]
fn pushed_work_2616_already_merged_changes_require_post_merge_verification_and_never_republish() {
    let base_sha = "1".repeat(40);
    let merge_commit = "9".repeat(40);
    let change_verified = BTreeMap::from([(
        "README.md".to_string(),
        BlobChange::from_bytes(BlobChangeKind::Modified, b"merged verified"),
    )]);
    let change_unverified = BTreeMap::from([(
        "docs/guide.md".to_string(),
        BlobChange::from_bytes(BlobChangeKind::Added, b"merged unverified"),
    )]);

    let req = PushedWorkRecoveryRequest {
        acting_agent_id: "agent-recovery".to_string(),
        base_branch: "master".to_string(),
        current_base_sha: base_sha.clone(),
        live_claims: vec![],
        remote_heads: vec![
            RemoteBranchHead {
                branch: "agent/peer/already-merged-verified".to_string(),
                head_sha: "a".repeat(40),
                base_sha: base_sha.clone(),
                tree_oid: None,
                task_id: None,
                full_change_set: change_verified.clone(),
                has_signed_history: true,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "a".repeat(40),
                    validated_base_sha: base_sha.clone(),
                    receipt_id: "r-v".to_string(),
                },
                gate_failures: vec![],
            },
            RemoteBranchHead {
                branch: "agent/peer/already-merged-needs-verify".to_string(),
                head_sha: "b".repeat(40),
                base_sha: base_sha.clone(),
                tree_oid: None,
                task_id: None,
                full_change_set: change_unverified.clone(),
                has_signed_history: true,
                push_banner_observed: true,
                validation_state: BranchValidationState::Validated {
                    validated_head_sha: "b".repeat(40),
                    validated_base_sha: base_sha.clone(),
                    receipt_id: "r-u".to_string(),
                },
                gate_failures: vec![],
            },
        ],
        pull_requests: vec![
            ForgePullRequestState {
                number: 501,
                url: "https://github.com/org/repo/pull/501".to_string(),
                state: ForgePrState::Merged,
                head_branch: "agent/original/readme".to_string(),
                head_sha: "c".repeat(40),
                base_branch: "master".to_string(),
                base_sha: base_sha.clone(),
                merge_commit_sha: Some(merge_commit),
                post_merge_verified: true,
                full_change_set: change_verified,
            },
            ForgePullRequestState {
                number: 502,
                url: "https://github.com/org/repo/pull/502".to_string(),
                state: ForgePrState::Merged,
                head_branch: "agent/original/guide".to_string(),
                head_sha: "d".repeat(40),
                base_branch: "master".to_string(),
                base_sha: base_sha.clone(),
                merge_commit_sha: None,
                post_merge_verified: false,
                full_change_set: change_unverified,
            },
        ],
        publication_receipts: vec![],
    };

    let plan = reconcile_pushed_work(&req);
    assert!(
        plan.actionable_branches.is_empty(),
        "already-merged changes must never be republished"
    );

    let verified_entry = plan
        .entries
        .iter()
        .find(|e| e.branch == "agent/peer/already-merged-verified")
        .unwrap();
    assert_eq!(verified_entry.disposition, DeliveryDisposition::Superseded);
    assert_eq!(
        verified_entry.action,
        RecoveryActionKind::RecordSupersededOrMerged
    );
    assert!(verified_entry.post_merge_verified);
    assert!(!verified_entry.post_merge_verification_required);
    assert!(!verified_entry.authorizes_branch_deletion);

    let unverified_entry = plan
        .entries
        .iter()
        .find(|e| e.branch == "agent/peer/already-merged-needs-verify")
        .unwrap();
    assert_eq!(
        unverified_entry.disposition,
        DeliveryDisposition::Superseded
    );
    assert_eq!(
        unverified_entry.action,
        RecoveryActionKind::VerifyPostMergeOnBase
    );
    assert!(!unverified_entry.post_merge_verified);
    assert!(unverified_entry.post_merge_verification_required);
    assert!(!unverified_entry.authorizes_branch_deletion);
}
