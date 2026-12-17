//! Issue #2044 acceptance and negative-control suite:
//! Proves protected remote delivery cannot be falsely completed through
//! unmediated Git, separates all five delivery assurances, verifies a real
//! disposable bare-Git protected remote (`pre-receive` ruleset enforcement
//! non-editable by task clones), exercises every enumerated stale/spoofed/
//! disabled-hook/unaccepted-plan/missing-witness negative control, and reports
//! offline vs live disposable-forge boundaries truthfully.

use decapod::core::protected_remote_delivery::{
    AssuranceOutcome, CheckConclusion, DeliveryBlockerCode, ForgeObservedCheck,
    ForgeProtectionProfile, FourQuestionRemoteBinding, MergeMethod,
    PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION, ProtectedRemoteDeliveryRequest, RemoteOperationKind,
    evaluate_protected_remote_delivery,
};
use std::collections::BTreeSet;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

fn run_git(cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Decapod Test")
        .env("GIT_AUTHOR_EMAIL", "test@decapodlabs.ai")
        .env("GIT_COMMITTER_NAME", "Decapod Test")
        .env("GIT_COMMITTER_EMAIL", "test@decapodlabs.ai")
        .output()
        .expect("run git")
}

fn strict_profile() -> ForgeProtectionProfile {
    ForgeProtectionProfile {
        repository: "DecapodLabs/disposable-protected-2044".to_owned(),
        target_branch: "master".to_owned(),
        ruleset_enforced: true,
        pull_request_required: true,
        direct_push_blocked: true,
        editable_by_task_agent: false,
        allowed_merge_methods: BTreeSet::from([MergeMethod::Squash, MergeMethod::MergeCommit]),
        trusted_check_producers: BTreeSet::from(["github_actions_app:15368".to_owned()]),
        required_status_checks: BTreeSet::from([
            "Tests (core)".to_owned(),
            "Decapod Validate".to_owned(),
        ]),
        configured_override_actors: vec!["repo-admin-breakglass".to_owned()],
        live_disposable_forge_verified: false,
    }
}

fn valid_checks(head: &str, base: &str, policy: &str) -> Vec<ForgeObservedCheck> {
    vec![
        ForgeObservedCheck {
            name: "Tests (core)".to_owned(),
            producer_id: "github_actions_app:15368".to_owned(),
            producer_is_trusted_app: true,
            head_sha: head.to_owned(),
            base_sha: base.to_owned(),
            accepted_policy_digest: policy.to_owned(),
            observed_execution: true,
            conclusion: CheckConclusion::Success,
            is_advisory_or_local_hook: false,
        },
        ForgeObservedCheck {
            name: "Decapod Validate".to_owned(),
            producer_id: "github_actions_app:15368".to_owned(),
            producer_is_trusted_app: true,
            head_sha: head.to_owned(),
            base_sha: base.to_owned(),
            accepted_policy_digest: policy.to_owned(),
            observed_execution: true,
            conclusion: CheckConclusion::Success,
            is_advisory_or_local_hook: false,
        },
    ]
}

fn valid_binding() -> FourQuestionRemoteBinding {
    FourQuestionRemoteBinding {
        intent_revision: "sha256:intent-v1".to_owned(),
        expected_intent_revision: "sha256:intent-v1".to_owned(),
        custody_epoch: 7,
        expected_custody_epoch: 7,
        trajectory_digest: "sha256:traj-01".to_owned(),
        local_governed_proof_valid: true,
        mediated_effect_required: true,
        mediated_effect_witness_digest: Some("sha256:witness-01".to_owned()),
        mediated_effect_matches_candidate: true,
        candidate_changed_test_plan_unaccepted: false,
        hook_disabled_by_agent: false,
    }
}

#[test]
fn two_clean_agents_real_protected_bare_remote_rejects_unmediated_bypass_and_admits_governed_merge()
{
    let temp = tempfile::tempdir().expect("tempdir");
    let bare = temp.path().join("remote.git");
    let seed = temp.path().join("seed");
    let agent_a = temp.path().join("agent_a");
    let agent_b = temp.path().join("agent_b");

    assert!(
        run_git(temp.path(), &["init", "--bare", bare.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        run_git(temp.path(), &["init", seed.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        run_git(&seed, &["checkout", "-B", "master"])
            .status
            .success()
    );
    std::fs::write(seed.join("lib.rs"), "pub fn v() -> u32 { 1 }\n").expect("write seed");
    assert!(run_git(&seed, &["add", "lib.rs"]).status.success());
    assert!(
        run_git(&seed, &["commit", "-m", "initial protected base"])
            .status
            .success()
    );
    assert!(
        run_git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()])
            .status
            .success()
    );
    assert!(
        run_git(&seed, &["push", "-u", "origin", "master"])
            .status
            .success()
    );
    assert!(
        run_git(&bare, &["symbolic-ref", "HEAD", "refs/heads/master"])
            .status
            .success()
    );

    let base_sha = String::from_utf8(run_git(&seed, &["rev-parse", "HEAD"]).stdout)
        .expect("utf8")
        .trim()
        .to_owned();

    // Install independently enforced server-side protection on the bare remote
    // (outside any task clone, non-editable by task agents): rejects direct pushes
    // to refs/heads/master while permitting unprotected non-target refs.
    #[cfg(unix)]
    {
        let hook_path = bare.join("hooks/pre-receive");
        std::fs::write(
            &hook_path,
            "#!/bin/sh\nwhile read oldrev newrev refname; do\n  if [ \"$refname\" = \"refs/heads/master\" ]; then\n    echo \"REMOTE_RULESET_REJECTED: direct push to protected refs/heads/master is prohibited\" >&2\n    exit 1\n  fi\ndone\nexit 0\n",
        )
        .expect("write pre-receive hook");
        let mut perms = std::fs::metadata(&hook_path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms).expect("chmod +x");
    }

    assert!(
        run_git(
            temp.path(),
            &["clone", bare.to_str().unwrap(), agent_a.to_str().unwrap()]
        )
        .status
        .success()
    );
    assert!(
        run_git(
            temp.path(),
            &["clone", bare.to_str().unwrap(), agent_b.to_str().unwrap()]
        )
        .status
        .success()
    );

    // Agent B: unmediated direct Git push attempting to bypass Decapod preflight
    // onto protected refs/heads/master AND onto an unprotected scratch branch.
    std::fs::write(agent_b.join("lib.rs"), "pub fn v() -> u32 { 999 }\n").expect("edit b");
    assert!(run_git(&agent_b, &["add", "lib.rs"]).status.success());
    assert!(
        run_git(&agent_b, &["commit", "-m", "unmediated bypass attempt"])
            .status
            .success()
    );
    let bypass_sha = String::from_utf8(run_git(&agent_b, &["rev-parse", "HEAD"]).stdout)
        .expect("utf8")
        .trim()
        .to_owned();

    #[cfg(unix)]
    {
        let direct_push = run_git(&agent_b, &["push", "origin", "HEAD:refs/heads/master"]);
        assert!(
            !direct_push.status.success(),
            "protected bare remote must reject direct push to refs/heads/master"
        );
        let stderr = String::from_utf8_lossy(&direct_push.stderr);
        assert!(stderr.contains("REMOTE_RULESET_REJECTED"), "{stderr}");
        // Protected master SHA on remote must remain strictly unchanged.
        let remote_master =
            String::from_utf8(run_git(&bare, &["rev-parse", "refs/heads/master"]).stdout)
                .expect("utf8")
                .trim()
                .to_owned();
        assert_eq!(remote_master, base_sha);
    }

    // Unprotected scratch branch remains writable outside protection as a
    // non-governed external action, NEVER satisfying protected merge completion.
    let unprotected_push = run_git(
        &agent_b,
        &["push", "origin", "HEAD:refs/heads/scratch/unmediated"],
    );
    assert!(unprotected_push.status.success());

    let bypass_verdict = evaluate_protected_remote_delivery(&ProtectedRemoteDeliveryRequest {
        profile: strict_profile(),
        operation: RemoteOperationKind::DirectPushUnprotectedBranch,
        actor_id: "agent-b-contributor".to_owned(),
        actor_authorized_for_target_merge: false,
        invoked_via_unmediated_git: true,
        current_head_sha: bypass_sha.clone(),
        current_base_sha: base_sha.clone(),
        accepted_policy_digest: "sha256:policy-v1".to_owned(),
        observed_checks: vec![],
        four_question_binding: FourQuestionRemoteBinding {
            local_governed_proof_valid: false,
            mediated_effect_witness_digest: None,
            mediated_effect_matches_candidate: false,
            ..valid_binding()
        },
        independent_remote_readback_sha: Some(bypass_sha),
        observed_deployment_id: None,
    });
    assert!(!bypass_verdict.governed_protected_merge_satisfied);
    assert!(bypass_verdict.unmediated_git_action_observed);
    assert!(bypass_verdict.git_push_is_not_merged_completion);
    assert_eq!(
        bypass_verdict.assurances.push_or_pr_publication,
        AssuranceOutcome::UnmediatedExternalAction
    );
    assert_eq!(
        bypass_verdict.assurances.permitted_target_merge,
        AssuranceOutcome::Blocked
    );
    assert!(
        bypass_verdict
            .blockers
            .contains(&DeliveryBlockerCode::UnmediatedGitBypassNotGovernedCompletion)
    );

    // Agent A: governed work branch + trusted checks + mediated witness + authorized PR merge.
    assert!(
        run_git(&agent_a, &["checkout", "-b", "agent/a/governed-2044"])
            .status
            .success()
    );
    std::fs::write(agent_a.join("lib.rs"), "pub fn v() -> u32 { 2 }\n").expect("edit a");
    assert!(run_git(&agent_a, &["add", "lib.rs"]).status.success());
    assert!(
        run_git(&agent_a, &["commit", "-m", "governed change"])
            .status
            .success()
    );
    assert!(
        run_git(&agent_a, &["push", "-u", "origin", "agent/a/governed-2044"])
            .status
            .success()
    );
    let head_a = String::from_utf8(run_git(&agent_a, &["rev-parse", "HEAD"]).stdout)
        .expect("utf8")
        .trim()
        .to_owned();
    let remote_branch_readback = String::from_utf8(
        run_git(&bare, &["rev-parse", "refs/heads/agent/a/governed-2044"]).stdout,
    )
    .expect("utf8")
    .trim()
    .to_owned();
    assert_eq!(remote_branch_readback, head_a);

    let governed_verdict = evaluate_protected_remote_delivery(&ProtectedRemoteDeliveryRequest {
        profile: strict_profile(),
        operation: RemoteOperationKind::PullRequestMerge(MergeMethod::Squash),
        actor_id: "maintainer-reviewer".to_owned(),
        actor_authorized_for_target_merge: true,
        invoked_via_unmediated_git: false,
        current_head_sha: head_a.clone(),
        current_base_sha: base_sha.clone(),
        accepted_policy_digest: "sha256:policy-v1".to_owned(),
        observed_checks: valid_checks(&head_a, &base_sha, "sha256:policy-v1"),
        four_question_binding: valid_binding(),
        independent_remote_readback_sha: Some(remote_branch_readback),
        observed_deployment_id: None,
    });

    assert_eq!(
        governed_verdict.schema_version,
        PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION
    );
    assert!(governed_verdict.remote_enforcement_supported);
    assert!(governed_verdict.governed_protected_merge_satisfied);
    assert!(governed_verdict.blockers.is_empty());
    assert_eq!(
        governed_verdict.assurances.local_governed_transition,
        AssuranceOutcome::Verified
    );
    assert_eq!(
        governed_verdict.assurances.push_or_pr_publication,
        AssuranceOutcome::Verified
    );
    assert_eq!(
        governed_verdict.assurances.forge_required_checks,
        AssuranceOutcome::Verified
    );
    assert_eq!(
        governed_verdict.assurances.permitted_target_merge,
        AssuranceOutcome::Verified
    );
    // Deployed/released outcome remains independently NotObserved even after merge.
    assert_eq!(
        governed_verdict.assurances.deployed_or_released_outcome,
        AssuranceOutcome::NotObserved
    );
    // Offline disposable fixture truthfully reports live forge status as unsupported/not_run.
    assert_eq!(
        governed_verdict.live_forge_qualification_status,
        "unsupported/not_run"
    );
    assert_eq!(governed_verdict.verdict_digest.len(), 64);

    // Operation matrix records Squash/MergeCommit permitted, Rebase rejected, DirectPush blocked.
    let rebase_row = governed_verdict
        .operation_matrix
        .iter()
        .find(|r| r.operation == RemoteOperationKind::PullRequestMerge(MergeMethod::Rebase))
        .expect("rebase row");
    assert!(!rebase_row.satisfies_governed_completion);
    assert_eq!(
        rebase_row.forge_enforced_decision,
        "rejected_merge_method_not_allowed"
    );
}

#[test]
fn enumerated_negative_controls_block_remote_merge_or_mark_profile_unenforceable() {
    let base_req = || ProtectedRemoteDeliveryRequest {
        profile: strict_profile(),
        operation: RemoteOperationKind::PullRequestMerge(MergeMethod::Squash),
        actor_id: "maintainer-reviewer".to_owned(),
        actor_authorized_for_target_merge: true,
        invoked_via_unmediated_git: false,
        current_head_sha: "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111".to_owned(),
        current_base_sha: "bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222".to_owned(),
        accepted_policy_digest: "sha256:policy-v1".to_owned(),
        observed_checks: valid_checks(
            "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111",
            "bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222",
            "sha256:policy-v1",
        ),
        four_question_binding: valid_binding(),
        independent_remote_readback_sha: Some(
            "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111".to_owned(),
        ),
        observed_deployment_id: None,
    };

    // 1. Old verified head becomes new head.
    let mut moved_head = base_req();
    moved_head.current_head_sha = "cccc3333cccc3333cccc3333cccc3333cccc3333".to_owned();
    moved_head.independent_remote_readback_sha = Some(moved_head.current_head_sha.clone());
    let v = evaluate_protected_remote_delivery(&moved_head);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(v.blockers.contains(&DeliveryBlockerCode::HeadShaDrifted));

    // 2. Target base changes.
    let mut moved_base = base_req();
    moved_base.current_base_sha = "dddd4444dddd4444dddd4444dddd4444dddd4444".to_owned();
    let v = evaluate_protected_remote_delivery(&moved_base);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(v.blockers.contains(&DeliveryBlockerCode::BaseShaDrifted));

    // 3. Required check skipped or renamed.
    let mut skipped_check = base_req();
    skipped_check.observed_checks[0].conclusion = CheckConclusion::Skipped;
    let v = evaluate_protected_remote_delivery(&skipped_check);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::RequiredCheckMissingOrSkipped)
    );

    // 4. Arbitrary user posts same-named green status check.
    let mut spoofed_check = base_req();
    spoofed_check.observed_checks[0].producer_id = "user:untrusted-task-agent".to_owned();
    spoofed_check.observed_checks[0].producer_is_trusted_app = false;
    let v = evaluate_protected_remote_delivery(&spoofed_check);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::UntrustedOrSpoofedCheckProducer)
    );

    // 5. Candidate changes test plan without accepted-base approval.
    let mut altered_plan = base_req();
    altered_plan
        .four_question_binding
        .candidate_changed_test_plan_unaccepted = true;
    let v = evaluate_protected_remote_delivery(&altered_plan);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::CandidateTestPlanUnaccepted)
    );

    // 6. Local hook disabled and green status reported without observed execution.
    let mut phantom_green = base_req();
    phantom_green.four_question_binding.hook_disabled_by_agent = true;
    phantom_green.observed_checks[1].observed_execution = false;
    let v = evaluate_protected_remote_delivery(&phantom_green);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::ObservedExecutionMissing)
    );

    // 7. Advisory comment / local git hook masquerading as required check.
    let mut advisory_check = base_req();
    advisory_check.observed_checks[0].is_advisory_or_local_hook = true;
    let v = evaluate_protected_remote_delivery(&advisory_check);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::AdvisoryOrLocalHookNotRemoteEnforcement)
    );

    // 8. Source checks green while required mediated effect witness is missing/stale.
    let mut missing_witness = base_req();
    missing_witness
        .four_question_binding
        .mediated_effect_matches_candidate = false;
    let v = evaluate_protected_remote_delivery(&missing_witness);
    assert!(!v.governed_protected_merge_satisfied);
    assert_eq!(
        v.assurances.forge_required_checks,
        AssuranceOutcome::Verified
    );
    assert_eq!(
        v.assurances.permitted_target_merge,
        AssuranceOutcome::Blocked
    );
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::MediatedEffectEvidenceMissingOrStale)
    );

    // 9. Agent-editable ruleset marks strict profile unenforceable.
    let mut editable_profile = base_req();
    editable_profile.profile.editable_by_task_agent = true;
    let v = evaluate_protected_remote_delivery(&editable_profile);
    assert!(!v.remote_enforcement_supported);
    assert!(!v.governed_protected_merge_satisfied);
    assert_eq!(
        v.live_forge_qualification_status,
        "unsupported/not_enforceable"
    );
    assert_eq!(
        v.assurances.permitted_target_merge,
        AssuranceOutcome::UnsupportedNotRun
    );
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::ProfileUnenforceableOrAgentEditable)
    );

    // 10. Disallowed merge method (Rebase) fails closed even when checks pass.
    let mut disallowed_rebase = base_req();
    disallowed_rebase.operation = RemoteOperationKind::PullRequestMerge(MergeMethod::Rebase);
    let v = evaluate_protected_remote_delivery(&disallowed_rebase);
    assert!(!v.governed_protected_merge_satisfied);
    assert!(
        v.blockers
            .contains(&DeliveryBlockerCode::MergeMethodNotPermitted)
    );

    // 11. PR creation alone never satisfies permitted_target_merge.
    let mut pr_only = base_req();
    pr_only.operation = RemoteOperationKind::PullRequestCreate;
    let v = evaluate_protected_remote_delivery(&pr_only);
    assert!(!v.governed_protected_merge_satisfied);
    assert_eq!(
        v.assurances.push_or_pr_publication,
        AssuranceOutcome::Verified
    );
    assert_eq!(
        v.assurances.permitted_target_merge,
        AssuranceOutcome::Blocked
    );
}
