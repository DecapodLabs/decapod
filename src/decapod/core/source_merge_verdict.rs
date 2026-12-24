//! Full GitHub Actions verdict gate for source merges (#2248).
//!
//! Closes the merge-boundary gap documented in #2248 (PR #2243): even when all
//! push workflows and a narrow subset of branch-protection status checks pass
//! (e.g., `Tests (core)` and `Supabase consumer (offline fixtures)`), an
//! ordinary or manual source merge MUST wait for `Tests (integration)` and
//! every other applicable GitHub Actions check (App ID `15368`) on the exact
//! `(head_sha, base_sha)` candidate, while preserving distinct `MetadataOnly`
//! workflow classification so skipped source-only jobs never block metadata
//! publication.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const SOURCE_MERGE_VERDICT_SCHEMA_VERSION: &str = "decapod.source-merge-verdict.v1";
pub const GITHUB_ACTIONS_APP_ID: u64 = 15368;

/// Workflow event trigger retained separately for push vs pull_request proof.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowTriggerEvent {
    Push,
    PullRequest,
}

/// Candidate change classification separating source PRs from metadata-only updates.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CandidateWorkflowClassification {
    SourceChange,
    MetadataOnly,
}

/// Merge boundary being evaluated.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MergeRoute {
    OrdinarySourceMerge,
    ManualMerge,
    MetadataPublication,
}

/// Execution lifecycle state of a GitHub Actions job.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionsJobStatus {
    Queued,
    InProgress,
    Completed,
}

/// Terminal conclusion of a GitHub Actions job.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionsJobConclusion {
    Success,
    Failure,
    Skipped,
    Cancelled,
    TimedOut,
    Neutral,
}

/// Typed blocker codes explaining why a merge cannot proceed ahead of full Actions proof.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SourceMergeBlockerCode {
    UnassignedOrQueuedRequiredJob,
    MissingRequiredActionsJob,
    FailedOrCancelledRequiredJob,
    SkippedRequiredSourceJob,
    HeadOrBaseShaMismatch,
    UnrelatedCheckProviderRejected,
    BranchRuleGapBeforeFullVerdict,
    IncompletePullRequestWorkflow,
    MissingWorkflowCompletionTimestamp,
}

/// Single observed GitHub Actions job inside a workflow run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservedActionsJob {
    pub name: String,
    pub status: ActionsJobStatus,
    pub conclusion: Option<ActionsJobConclusion>,
    pub runner_assigned: bool,
    pub completed_at: Option<String>,
}

/// Observed GitHub Actions workflow run with exact head, base, attempt, and timing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowRunObservation {
    pub workflow_path: String,
    pub event: WorkflowTriggerEvent,
    pub run_id: u64,
    pub attempt: u32,
    pub head_sha: String,
    pub base_sha: String,
    pub provider_app_id: u64,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub jobs: Vec<ObservedActionsJob>,
}

/// Observed branch-protection required check configuration on the target branch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BranchRuleCheckSnapshot {
    pub target_branch: String,
    pub required_status_checks: BTreeSet<String>,
    pub enforce_admins: bool,
}

/// Retained provenance summary for each push or pull_request workflow run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkflowTimingRecord {
    pub workflow_path: String,
    pub event: WorkflowTriggerEvent,
    pub run_id: u64,
    pub attempt: u32,
    pub head_sha: String,
    pub base_sha: String,
    pub provider_app_id: u64,
    pub completed_at: Option<String>,
    pub exact_candidate_match: bool,
    pub all_jobs_terminal_success: bool,
}

/// Evaluation input for verifying full GitHub Actions verdict before merge (#2248).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceMergeVerdictRequest {
    pub repository: String,
    pub target_branch: String,
    pub exact_head_sha: String,
    pub exact_base_sha: String,
    pub classification: CandidateWorkflowClassification,
    pub merge_route: MergeRoute,
    pub branch_rules: BranchRuleCheckSnapshot,
    pub applicable_source_checks: BTreeSet<String>,
    pub applicable_metadata_checks: BTreeSet<String>,
    pub source_only_checks: BTreeSet<String>,
    pub workflow_runs: Vec<WorkflowRunObservation>,
}

/// Deterministic verdict establishing whether the full GitHub Actions gate is
/// satisfied for the exact candidate before merge (#2248).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceMergeVerdict {
    pub schema_version: String,
    pub binary_version: String,
    pub repository: String,
    pub target_branch: String,
    pub exact_head_sha: String,
    pub exact_base_sha: String,
    pub classification: CandidateWorkflowClassification,
    pub merge_route: MergeRoute,
    pub merge_admitted: bool,
    pub branch_rules_cover_full_actions_gate: bool,
    pub missing_branch_rule_checks: Vec<String>,
    pub satisfied_checks: Vec<String>,
    pub skipped_source_only_checks: Vec<String>,
    pub pending_or_unassigned_checks: Vec<String>,
    pub push_workflows: Vec<WorkflowTimingRecord>,
    pub pull_request_workflows: Vec<WorkflowTimingRecord>,
    pub blockers: Vec<SourceMergeBlockerCode>,
    pub verdict_digest: String,
}

/// Evaluate whether a source or metadata candidate has obtained the complete
/// GitHub Actions verdict (App `15368`) on exact `(exact_head_sha, exact_base_sha)`
/// before merge (#2248).
#[must_use]
pub fn evaluate_source_merge_verdict(request: &SourceMergeVerdictRequest) -> SourceMergeVerdict {
    let mut blockers = BTreeSet::new();
    let mut push_workflows = Vec::new();
    let mut pull_request_workflows = Vec::new();

    // Map check name -> latest exact-candidate GitHub Actions PR job observation.
    let mut pr_jobs_by_name: BTreeMap<String, (u32, ObservedActionsJob)> = BTreeMap::new();
    let mut saw_exact_pr_workflow = false;

    for run in &request.workflow_runs {
        let exact_match =
            run.head_sha == request.exact_head_sha && run.base_sha == request.exact_base_sha;
        let trusted_provider = run.provider_app_id == GITHUB_ACTIONS_APP_ID;
        if !trusted_provider {
            blockers.insert(SourceMergeBlockerCode::UnrelatedCheckProviderRejected);
        }
        if !exact_match {
            blockers.insert(SourceMergeBlockerCode::HeadOrBaseShaMismatch);
        }

        let all_jobs_terminal_success = !run.jobs.is_empty()
            && run.jobs.iter().all(|j| {
                j.status == ActionsJobStatus::Completed
                    && matches!(
                        j.conclusion,
                        Some(ActionsJobConclusion::Success | ActionsJobConclusion::Skipped)
                    )
                    && j.completed_at
                        .as_deref()
                        .is_some_and(|t| !t.trim().is_empty())
            });

        let timing = WorkflowTimingRecord {
            workflow_path: run.workflow_path.clone(),
            event: run.event,
            run_id: run.run_id,
            attempt: run.attempt,
            head_sha: run.head_sha.clone(),
            base_sha: run.base_sha.clone(),
            provider_app_id: run.provider_app_id,
            completed_at: run.completed_at.clone(),
            exact_candidate_match: exact_match,
            all_jobs_terminal_success,
        };

        match run.event {
            WorkflowTriggerEvent::Push => push_workflows.push(timing),
            WorkflowTriggerEvent::PullRequest => {
                pull_request_workflows.push(timing);
                if exact_match && trusted_provider {
                    saw_exact_pr_workflow = true;
                    if run
                        .completed_at
                        .as_deref()
                        .is_none_or(|t| t.trim().is_empty())
                    {
                        blockers.insert(SourceMergeBlockerCode::IncompletePullRequestWorkflow);
                    }
                    for job in &run.jobs {
                        let should_replace = pr_jobs_by_name
                            .get(&job.name)
                            .is_none_or(|(prev_attempt, _)| run.attempt >= *prev_attempt);
                        if should_replace {
                            pr_jobs_by_name.insert(job.name.clone(), (run.attempt, job.clone()));
                        }
                    }
                }
            }
        }
    }

    if !saw_exact_pr_workflow {
        blockers.insert(SourceMergeBlockerCode::IncompletePullRequestWorkflow);
    }

    let required_checks: &BTreeSet<String> = match request.classification {
        CandidateWorkflowClassification::SourceChange => &request.applicable_source_checks,
        CandidateWorkflowClassification::MetadataOnly => &request.applicable_metadata_checks,
    };

    let missing_branch_rule_checks: Vec<String> = required_checks
        .iter()
        .filter(|check| !request.branch_rules.required_status_checks.contains(*check))
        .cloned()
        .collect();
    let branch_rules_cover_full_actions_gate = missing_branch_rule_checks.is_empty();

    // For source changes on ordinary/manual merge routes, narrow branch rules
    // that omit applicable Actions checks (like `Tests (integration)` in #2243)
    // must be flagged explicitly so merges never rely on partial rules alone.
    if request.classification == CandidateWorkflowClassification::SourceChange
        && matches!(
            request.merge_route,
            MergeRoute::OrdinarySourceMerge | MergeRoute::ManualMerge
        )
        && !branch_rules_cover_full_actions_gate
    {
        blockers.insert(SourceMergeBlockerCode::BranchRuleGapBeforeFullVerdict);
    }

    let mut satisfied_checks = Vec::new();
    let mut pending_or_unassigned_checks = Vec::new();

    for check_name in required_checks {
        let Some((_attempt, job)) = pr_jobs_by_name.get(check_name) else {
            blockers.insert(SourceMergeBlockerCode::MissingRequiredActionsJob);
            pending_or_unassigned_checks.push(check_name.clone());
            continue;
        };

        match job.status {
            ActionsJobStatus::Queued | ActionsJobStatus::InProgress => {
                blockers.insert(SourceMergeBlockerCode::UnassignedOrQueuedRequiredJob);
                pending_or_unassigned_checks.push(check_name.clone());
            }
            ActionsJobStatus::Completed => {
                if !job.runner_assigned && job.conclusion != Some(ActionsJobConclusion::Skipped) {
                    blockers.insert(SourceMergeBlockerCode::UnassignedOrQueuedRequiredJob);
                    pending_or_unassigned_checks.push(check_name.clone());
                    continue;
                }
                if job
                    .completed_at
                    .as_deref()
                    .is_none_or(|t| t.trim().is_empty())
                {
                    blockers.insert(SourceMergeBlockerCode::MissingWorkflowCompletionTimestamp);
                }
                match job.conclusion {
                    Some(ActionsJobConclusion::Success) => {
                        satisfied_checks.push(check_name.clone());
                    }
                    Some(ActionsJobConclusion::Skipped) => {
                        blockers.insert(SourceMergeBlockerCode::SkippedRequiredSourceJob);
                        pending_or_unassigned_checks.push(check_name.clone());
                    }
                    _ => {
                        blockers.insert(SourceMergeBlockerCode::FailedOrCancelledRequiredJob);
                        pending_or_unassigned_checks.push(check_name.clone());
                    }
                }
            }
        }
    }

    // For MetadataOnly classification, record skipped source-only jobs explicitly
    // and ensure they do NOT block metadata publication.
    let mut skipped_source_only_checks = Vec::new();
    if request.classification == CandidateWorkflowClassification::MetadataOnly {
        for source_only in &request.source_only_checks {
            if let Some((_attempt, job)) = pr_jobs_by_name.get(source_only)
                && job.status == ActionsJobStatus::Completed
                && job.conclusion == Some(ActionsJobConclusion::Skipped)
            {
                skipped_source_only_checks.push(source_only.clone());
            }
        }
    }

    let blockers_vec: Vec<SourceMergeBlockerCode> = blockers.into_iter().collect();
    let merge_admitted = blockers_vec.is_empty() && satisfied_checks.len() == required_checks.len();

    let digest_payload = serde_json::json!({
        "schema_version": SOURCE_MERGE_VERDICT_SCHEMA_VERSION,
        "repository": request.repository,
        "target_branch": request.target_branch,
        "exact_head_sha": request.exact_head_sha,
        "exact_base_sha": request.exact_base_sha,
        "classification": request.classification,
        "merge_route": request.merge_route,
        "merge_admitted": merge_admitted,
        "missing_branch_rule_checks": missing_branch_rule_checks,
        "satisfied_checks": satisfied_checks,
        "skipped_source_only_checks": skipped_source_only_checks,
        "push_workflows": push_workflows,
        "pull_request_workflows": pull_request_workflows,
        "blockers": blockers_vec,
    });
    let verdict_digest = format!(
        "{:x}",
        Sha256::digest(digest_payload.to_string().as_bytes())
    );

    SourceMergeVerdict {
        schema_version: SOURCE_MERGE_VERDICT_SCHEMA_VERSION.to_owned(),
        binary_version: env!("CARGO_PKG_VERSION").to_owned(),
        repository: request.repository.clone(),
        target_branch: request.target_branch.clone(),
        exact_head_sha: request.exact_head_sha.clone(),
        exact_base_sha: request.exact_base_sha.clone(),
        classification: request.classification,
        merge_route: request.merge_route,
        merge_admitted,
        branch_rules_cover_full_actions_gate,
        missing_branch_rule_checks,
        satisfied_checks,
        skipped_source_only_checks,
        pending_or_unassigned_checks,
        push_workflows,
        pull_request_workflows,
        blockers: blockers_vec,
        verdict_digest,
    }
}

/// Evidence supplied by the trusted per-PR verifier after checking signed
/// ancestry, current task lease, material spec review and individual duties.
/// A missing or withdrawn receipt must be omitted from the live observation.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShadowContribution {
    pub number: u64,
    pub head: String,
    pub dependencies: BTreeSet<u64>,
    pub custody_digest: String,
    pub approval_digest: String,
    pub obligations_digest: String,
}

/// Frozen at validation and independently reconstructed at the publication
/// boundary. The tree comes from resolving the candidate in the trusted store.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ShadowBatch {
    pub repository: String,
    pub base: String,
    pub candidate: String,
    pub tree: String,
    pub policy_digest: String,
    pub generator_digest: String,
    pub rules: BranchRuleCheckSnapshot,
    pub required: BTreeSet<String>,
    pub members: Vec<ShadowContribution>,
}

/// Return an audit digest only. This cannot authorize a merge. The caller owns
/// receipt authentication and the provider would have to enforce these same
/// observations atomically. No production route consumes this function.
pub fn shadow_batch_evidence(
    tested: &ShadowBatch,
    live: &ShadowBatch,
    actions: &SourceMergeVerdictRequest,
) -> Option<String> {
    fn hex(value: &str, width: usize) -> bool {
        value.len() == width
            && value.bytes().all(|b| b.is_ascii_hexdigit())
            && value.bytes().any(|b| b != b'0')
    }
    if tested != live
        || !(1..=8).contains(&tested.members.len())
        || tested.repository.trim().is_empty()
        || tested.repository != actions.repository
        || tested.rules != actions.branch_rules
        || tested.rules.target_branch != actions.target_branch
        || actions.target_branch.trim().is_empty()
        || tested.required.is_empty()
        || tested.required != actions.applicable_source_checks
        || !tested
            .rules
            .required_status_checks
            .is_subset(&tested.required)
        || tested.base != actions.exact_base_sha
        || tested.candidate != actions.exact_head_sha
        || actions.classification != CandidateWorkflowClassification::SourceChange
        || actions.merge_route != MergeRoute::OrdinarySourceMerge
        || !hex(&tested.base, 40)
        || !hex(&tested.candidate, 40)
        || !hex(&tested.tree, 40)
        || !hex(&tested.policy_digest, 64)
        || !hex(&tested.generator_digest, 64)
        || tested.base == tested.candidate
    {
        return None;
    }
    let mut seen = BTreeSet::new();
    let mut heads = BTreeSet::from([&tested.base, &tested.candidate]);
    for member in &tested.members {
        if member.number == 0
            || !member.dependencies.is_subset(&seen)
            || !seen.insert(member.number)
            || !hex(&member.head, 40)
            || !heads.insert(&member.head)
            || !hex(&member.custody_digest, 64)
            || !hex(&member.approval_digest, 64)
            || !hex(&member.obligations_digest, 64)
        {
            return None;
        }
    }
    // A name-only lookup cannot resolve competing observations. Require one
    // current PR job for each trusted requirement, even across reruns.
    let mut observed = BTreeSet::new();
    for run in &actions.workflow_runs {
        if run.event == WorkflowTriggerEvent::PullRequest {
            if run.attempt == 0 || run.run_id == 0 || run.workflow_path.trim().is_empty() {
                return None;
            }
            for job in &run.jobs {
                if tested.required.contains(&job.name) && !observed.insert(&job.name) {
                    return None;
                }
            }
        }
    }
    let verdict = evaluate_source_merge_verdict(actions);
    if !verdict.merge_admitted || !verdict.branch_rules_cover_full_actions_gate {
        return None;
    }
    let bytes = serde_json::to_vec(&(
        "decapod.shadow-batch.v1",
        tested,
        actions,
        verdict.verdict_digest,
    ))
    .ok()?;
    Some(format!("{:x}", Sha256::digest(bytes)))
}
