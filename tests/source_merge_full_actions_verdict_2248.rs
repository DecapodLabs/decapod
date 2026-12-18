//! Issue #2248 acceptance and regression suite:
//! Reproduces the exact PR #2243 merge-boundary gap (all 5 push workflows green,
//! narrow `master` branch rules green on `Tests (core)` and `Supabase consumer`,
//! while `Tests (integration)` in PR CI is still unassigned/queued), verifies
//! ordinary/manual source merges block until the full GitHub Actions App 15368
//! gate completes with exact `(head_sha, base_sha, attempt, completed_at)`
//! provenance, rejects unrelated providers and queued/missing jobs, and preserves
//! `MetadataOnly` classification so skipped source-only jobs never block metadata
//! publication.

use decapod::core::source_merge_verdict::{
    ActionsJobConclusion, ActionsJobStatus, BranchRuleCheckSnapshot,
    CandidateWorkflowClassification, GITHUB_ACTIONS_APP_ID, MergeRoute, ObservedActionsJob,
    SOURCE_MERGE_VERDICT_SCHEMA_VERSION, SourceMergeBlockerCode, SourceMergeVerdictRequest,
    WorkflowRunObservation, WorkflowTriggerEvent, evaluate_source_merge_verdict,
};
use std::collections::BTreeSet;

const HEAD_2243: &str = "857f4ecaae5696728bc7e4f6689561503478b5fc";
const BASE_2243: &str = "0f27ba589b905a99dfa7f2f027789ad2b13fdb93";

fn full_source_checks() -> BTreeSet<String> {
    BTreeSet::from([
        "Tests (core)".to_owned(),
        "Tests (cli)".to_owned(),
        "Tests (integration)".to_owned(),
        "Supabase consumer (offline fixtures)".to_owned(),
        "Decapod Validate".to_owned(),
    ])
}

fn metadata_checks() -> BTreeSet<String> {
    BTreeSet::from([
        "Release Metadata Classification".to_owned(),
        "Pre-Build Structural & Fingerprint Gate".to_owned(),
        "Commit Lint".to_owned(),
    ])
}

fn five_passing_push_workflows(head: &str, base: &str) -> Vec<WorkflowRunObservation> {
    [
        ".github/workflows/ci.yml",
        ".github/workflows/constitution-sync.yml",
        ".github/workflows/decapod-validate.yml",
        ".github/workflows/docs.yml",
        ".github/workflows/docs_sync.yml",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, wf)| WorkflowRunObservation {
        workflow_path: wf.to_owned(),
        event: WorkflowTriggerEvent::Push,
        run_id: 47644015821 + i as u64,
        attempt: 1,
        head_sha: head.to_owned(),
        base_sha: base.to_owned(),
        provider_app_id: GITHUB_ACTIONS_APP_ID,
        started_at: Some("2026-12-06T12:40:00Z".to_owned()),
        completed_at: Some("2026-12-06T13:20:00Z".to_owned()),
        jobs: vec![ObservedActionsJob {
            name: format!("push-check-{i}"),
            status: ActionsJobStatus::Completed,
            conclusion: Some(ActionsJobConclusion::Success),
            runner_assigned: true,
            completed_at: Some("2026-12-06T13:20:00Z".to_owned()),
        }],
    })
    .collect()
}

#[test]
fn pr_2243_scenario_blocks_source_merge_when_integration_job_unassigned_and_branch_rules_narrow() {
    let mut runs = five_passing_push_workflows(HEAD_2243, BASE_2243);
    runs.push(WorkflowRunObservation {
        workflow_path: ".github/workflows/ci.yml".to_owned(),
        event: WorkflowTriggerEvent::PullRequest,
        run_id: 47644019826,
        attempt: 1,
        head_sha: HEAD_2243.to_owned(),
        base_sha: BASE_2243.to_owned(),
        provider_app_id: GITHUB_ACTIONS_APP_ID,
        started_at: Some("2026-12-06T12:41:00Z".to_owned()),
        completed_at: None, // PR workflow still running at merge boundary!
        jobs: vec![
            ObservedActionsJob {
                name: "Tests (core)".to_owned(),
                status: ActionsJobStatus::Completed,
                conclusion: Some(ActionsJobConclusion::Success),
                runner_assigned: true,
                completed_at: Some("2026-12-06T13:18:00Z".to_owned()),
            },
            ObservedActionsJob {
                name: "Tests (cli)".to_owned(),
                status: ActionsJobStatus::Completed,
                conclusion: Some(ActionsJobConclusion::Success),
                runner_assigned: true,
                completed_at: Some("2026-12-06T13:19:00Z".to_owned()),
            },
            ObservedActionsJob {
                name: "Supabase consumer (offline fixtures)".to_owned(),
                status: ActionsJobStatus::Completed,
                conclusion: Some(ActionsJobConclusion::Success),
                runner_assigned: true,
                completed_at: Some("2026-12-06T13:15:00Z".to_owned()),
            },
            ObservedActionsJob {
                name: "Decapod Validate".to_owned(),
                status: ActionsJobStatus::Completed,
                conclusion: Some(ActionsJobConclusion::Success),
                runner_assigned: true,
                completed_at: Some("2026-12-06T13:14:00Z".to_owned()),
            },
            // Exact #2243 defect: Tests (integration) is still queued/unassigned!
            ObservedActionsJob {
                name: "Tests (integration)".to_owned(),
                status: ActionsJobStatus::Queued,
                conclusion: None,
                runner_assigned: false,
                completed_at: None,
            },
        ],
    });

    for route in [MergeRoute::OrdinarySourceMerge, MergeRoute::ManualMerge] {
        let verdict = evaluate_source_merge_verdict(&SourceMergeVerdictRequest {
            repository: "DecapodLabs/decapod".to_owned(),
            target_branch: "master".to_owned(),
            exact_head_sha: HEAD_2243.to_owned(),
            exact_base_sha: BASE_2243.to_owned(),
            classification: CandidateWorkflowClassification::SourceChange,
            merge_route: route,
            branch_rules: BranchRuleCheckSnapshot {
                target_branch: "master".to_owned(),
                required_status_checks: BTreeSet::from([
                    "Tests (core)".to_owned(),
                    "Supabase consumer (offline fixtures)".to_owned(),
                ]),
                enforce_admins: true,
            },
            applicable_source_checks: full_source_checks(),
            applicable_metadata_checks: metadata_checks(),
            source_only_checks: full_source_checks(),
            workflow_runs: runs.clone(),
        });

        assert_eq!(verdict.schema_version, SOURCE_MERGE_VERDICT_SCHEMA_VERSION);
        assert!(!verdict.merge_admitted);
        assert!(!verdict.branch_rules_cover_full_actions_gate);
        assert!(
            verdict
                .missing_branch_rule_checks
                .contains(&"Tests (integration)".to_owned())
        );
        assert!(
            verdict
                .pending_or_unassigned_checks
                .contains(&"Tests (integration)".to_owned())
        );
        assert_eq!(verdict.push_workflows.len(), 5);
        assert_eq!(verdict.pull_request_workflows.len(), 1);
        assert_eq!(verdict.pull_request_workflows[0].attempt, 1);
        assert!(verdict.pull_request_workflows[0].completed_at.is_none());
        assert!(
            verdict
                .blockers
                .contains(&SourceMergeBlockerCode::UnassignedOrQueuedRequiredJob)
        );
        assert!(
            verdict
                .blockers
                .contains(&SourceMergeBlockerCode::BranchRuleGapBeforeFullVerdict)
        );
        assert!(
            verdict
                .blockers
                .contains(&SourceMergeBlockerCode::IncompletePullRequestWorkflow)
        );
    }
}

#[test]
fn full_github_actions_verdict_admits_source_merge_and_rejects_unrelated_provider() {
    let mut runs = five_passing_push_workflows(HEAD_2243, BASE_2243);
    runs.push(WorkflowRunObservation {
        workflow_path: ".github/workflows/ci.yml".to_owned(),
        event: WorkflowTriggerEvent::PullRequest,
        run_id: 47644019826,
        attempt: 2,
        head_sha: HEAD_2243.to_owned(),
        base_sha: BASE_2243.to_owned(),
        provider_app_id: GITHUB_ACTIONS_APP_ID,
        started_at: Some("2026-12-06T12:41:00Z".to_owned()),
        completed_at: Some("2026-12-06T13:31:00Z".to_owned()),
        jobs: full_source_checks()
            .into_iter()
            .map(|name| ObservedActionsJob {
                name,
                status: ActionsJobStatus::Completed,
                conclusion: Some(ActionsJobConclusion::Success),
                runner_assigned: true,
                completed_at: Some("2026-12-06T13:30:45Z".to_owned()),
            })
            .collect(),
    });

    let base_req = SourceMergeVerdictRequest {
        repository: "DecapodLabs/decapod".to_owned(),
        target_branch: "master".to_owned(),
        exact_head_sha: HEAD_2243.to_owned(),
        exact_base_sha: BASE_2243.to_owned(),
        classification: CandidateWorkflowClassification::SourceChange,
        merge_route: MergeRoute::OrdinarySourceMerge,
        branch_rules: BranchRuleCheckSnapshot {
            target_branch: "master".to_owned(),
            required_status_checks: full_source_checks(),
            enforce_admins: true,
        },
        applicable_source_checks: full_source_checks(),
        applicable_metadata_checks: metadata_checks(),
        source_only_checks: full_source_checks(),
        workflow_runs: runs.clone(),
    };

    let green = evaluate_source_merge_verdict(&base_req);
    assert!(green.merge_admitted);
    assert!(green.branch_rules_cover_full_actions_gate);
    assert!(green.blockers.is_empty());
    assert_eq!(green.satisfied_checks.len(), 5);
    assert_eq!(green.pull_request_workflows[0].attempt, 2);
    assert_eq!(
        green.pull_request_workflows[0].completed_at.as_deref(),
        Some("2026-12-06T13:31:00Z")
    );
    assert_eq!(green.verdict_digest.len(), 64);

    // Negative control: unrelated provider app cannot substitute for GitHub Actions App 15368.
    let mut wrong_provider = base_req;
    wrong_provider.workflow_runs[5].provider_app_id = 99999;
    let rejected = evaluate_source_merge_verdict(&wrong_provider);
    assert!(!rejected.merge_admitted);
    assert!(
        rejected
            .blockers
            .contains(&SourceMergeBlockerCode::UnrelatedCheckProviderRejected)
    );
}

#[test]
fn metadata_only_classification_admits_skipped_source_only_jobs_without_weakening_source_prs() {
    let mut pr_jobs: Vec<ObservedActionsJob> = metadata_checks()
        .into_iter()
        .map(|name| ObservedActionsJob {
            name,
            status: ActionsJobStatus::Completed,
            conclusion: Some(ActionsJobConclusion::Success),
            runner_assigned: true,
            completed_at: Some("2026-12-06T14:05:00Z".to_owned()),
        })
        .collect();
    for src_only in full_source_checks() {
        pr_jobs.push(ObservedActionsJob {
            name: src_only,
            status: ActionsJobStatus::Completed,
            conclusion: Some(ActionsJobConclusion::Skipped),
            runner_assigned: false,
            completed_at: Some("2026-12-06T14:05:01Z".to_owned()),
        });
    }

    let pr_run = WorkflowRunObservation {
        workflow_path: ".github/workflows/ci.yml".to_owned(),
        event: WorkflowTriggerEvent::PullRequest,
        run_id: 47644099999,
        attempt: 1,
        head_sha: HEAD_2243.to_owned(),
        base_sha: BASE_2243.to_owned(),
        provider_app_id: GITHUB_ACTIONS_APP_ID,
        started_at: Some("2026-12-06T14:00:00Z".to_owned()),
        completed_at: Some("2026-12-06T14:05:05Z".to_owned()),
        jobs: pr_jobs,
    };

    // MetadataOnly publication succeeds cleanly when source-only jobs are skipped.
    let meta_verdict = evaluate_source_merge_verdict(&SourceMergeVerdictRequest {
        repository: "DecapodLabs/decapod".to_owned(),
        target_branch: "master".to_owned(),
        exact_head_sha: HEAD_2243.to_owned(),
        exact_base_sha: BASE_2243.to_owned(),
        classification: CandidateWorkflowClassification::MetadataOnly,
        merge_route: MergeRoute::MetadataPublication,
        branch_rules: BranchRuleCheckSnapshot {
            target_branch: "master".to_owned(),
            required_status_checks: metadata_checks(),
            enforce_admins: true,
        },
        applicable_source_checks: full_source_checks(),
        applicable_metadata_checks: metadata_checks(),
        source_only_checks: full_source_checks(),
        workflow_runs: vec![pr_run.clone()],
    });
    assert!(meta_verdict.merge_admitted);
    assert!(meta_verdict.blockers.is_empty());
    assert_eq!(meta_verdict.skipped_source_only_checks.len(), 5);

    // Same skipped source-only jobs MUST fail closed when classified as SourceChange!
    let source_verdict = evaluate_source_merge_verdict(&SourceMergeVerdictRequest {
        repository: "DecapodLabs/decapod".to_owned(),
        target_branch: "master".to_owned(),
        exact_head_sha: HEAD_2243.to_owned(),
        exact_base_sha: BASE_2243.to_owned(),
        classification: CandidateWorkflowClassification::SourceChange,
        merge_route: MergeRoute::OrdinarySourceMerge,
        branch_rules: BranchRuleCheckSnapshot {
            target_branch: "master".to_owned(),
            required_status_checks: full_source_checks(),
            enforce_admins: true,
        },
        applicable_source_checks: full_source_checks(),
        applicable_metadata_checks: metadata_checks(),
        source_only_checks: full_source_checks(),
        workflow_runs: vec![pr_run],
    });
    assert!(!source_verdict.merge_admitted);
    assert!(
        source_verdict
            .blockers
            .contains(&SourceMergeBlockerCode::SkippedRequiredSourceJob)
    );
}
