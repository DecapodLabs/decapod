//! Metadata-only barrier for the complete independently planned source suite.
//! Status/check URLs are untrusted locators, never success evidence. Every
//! imported Buildkite build is independently rebound to its exact workflow,
//! pipeline, repository, event and snapshot. Collect execution custody once only
//! after this barrier; a successful barrier is not a readiness verdict.
use super::github_artifacts as github;
use super::public_buildkite as buildkite;
use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

const ACCEPTED_TARGET_RECHECK_INTERVAL: Duration = Duration::from_secs(60);

/// Typed blocker/error prefix emitted when every bounded automatic retry for an
/// unacquired hosted-runner capacity cancellation is exhausted.
pub const HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE: &str = "HOSTED_RUNNER_CAPACITY_EXHAUSTED";

/// Default bounded automatic workflow reruns per GitHub Actions workflow when a
/// terminal attempt fails exclusively due to unacquired hosted-runner capacity.
pub const DEFAULT_MAX_HOSTED_RUNNER_CAPACITY_RETRIES: u32 = 3;
pub const MAX_HOSTED_RUNNER_CAPACITY_RETRIES_CEILING: u32 = 10;
pub const DEFAULT_HOSTED_RUNNER_RETRY_INITIAL_BACKOFF: Duration = Duration::from_secs(15);
pub const DEFAULT_HOSTED_RUNNER_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedRunnerRetryPolicy {
    pub max_retries: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}
impl Default for HostedRunnerRetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_MAX_HOSTED_RUNNER_CAPACITY_RETRIES,
            initial_backoff: DEFAULT_HOSTED_RUNNER_RETRY_INITIAL_BACKOFF,
            max_backoff: DEFAULT_HOSTED_RUNNER_RETRY_MAX_BACKOFF,
        }
    }
}
impl HostedRunnerRetryPolicy {
    pub fn validate(&self) -> Result<()> {
        ensure(
            self.max_retries <= MAX_HOSTED_RUNNER_CAPACITY_RETRIES_CEILING
                && self.initial_backoff <= Duration::from_secs(300)
                && self.max_backoff <= Duration::from_secs(300)
                && self.initial_backoff <= self.max_backoff,
            "invalid hosted-runner retry policy bounds",
        )
    }
    pub fn backoff_for_retry(&self, retries_already_used: u32) -> Duration {
        let factor = 1u32 << retries_already_used.min(4);
        self.initial_backoff
            .saturating_mul(factor)
            .min(self.max_backoff)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UnacquiredRunnerJobEvidence {
    pub job_id: u64,
    pub job_name: String,
    pub labels: Vec<String>,
    pub runner_id: u64,
    pub runner_name: String,
    pub steps_count: usize,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub queued_duration_secs: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ObservedJobFailureSummary {
    pub job_id: u64,
    pub job_name: String,
    pub status: String,
    pub conclusion: String,
    pub runner_id: Option<u64>,
    pub runner_name: Option<String>,
    pub steps_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AdvisoryJobWarning {
    pub workflow: String,
    pub run_id: u64,
    pub run_attempt: u32,
    pub job_id: u64,
    pub job_name: String,
    pub status: String,
    pub conclusion: String,
    pub unacquired_runner: bool,
    pub steps_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GithubWorkflowFailureClassification {
    /// Every non-success, non-skipped job in the terminal attempt was cancelled
    /// before any hosted runner acquired it (`runner_id == 0`/absent, empty
    /// `runner_name`, `0` executed steps, not `self-hosted`).
    UnacquiredHostedRunnerCapacity {
        jobs: Vec<UnacquiredRunnerJobEvidence>,
    },
    /// Every required job passed (`completed`/`success`) and every non-success
    /// job is explicitly classified as advisory by accepted target policy
    /// (never overlapping required catalog checks) (#2870).
    AdvisoryOnlyFlake {
        advisory_jobs: Vec<ObservedJobFailureSummary>,
        unacquired_advisory_jobs: Vec<UnacquiredRunnerJobEvidence>,
    },
    /// At least one job failed genuinely, was cancelled after runner acquisition
    /// or step execution, or no unacquired hosted-runner cancellation was observed.
    GenuineFailure {
        non_capacity_jobs: Vec<ObservedJobFailureSummary>,
        unacquired_jobs: Vec<UnacquiredRunnerJobEvidence>,
    },
}

/// Strictly classify a terminal non-success GitHub Actions workflow attempt from
/// its authenticated job list. Fails closed on any genuine failure, any job with
/// an assigned runner (`runner_id != 0` or non-empty `runner_name`), any job with
/// executed steps, any self-hosted job, or an empty/unrecognized job set.
pub fn classify_github_workflow_failure(
    run_conclusion: Option<&str>,
    jobs: &[github::GithubObservedJob],
) -> GithubWorkflowFailureClassification {
    classify_github_workflow_failure_with_policy(
        run_conclusion,
        jobs,
        &BTreeSet::new(),
        &BTreeSet::new(),
    )
}

/// Policy-aware classification separating required catalog obligations from
/// accepted advisory CI jobs (#2870). A job listed in `required_job_names` can
/// NEVER be treated as advisory even if also present in `advisory_job_names`.
pub fn classify_github_workflow_failure_with_policy(
    run_conclusion: Option<&str>,
    jobs: &[github::GithubObservedJob],
    required_job_names: &BTreeSet<String>,
    advisory_job_names: &BTreeSet<String>,
) -> GithubWorkflowFailureClassification {
    let mut required_unacquired_jobs = Vec::new();
    let mut required_non_capacity_jobs = Vec::new();
    let mut advisory_unacquired_jobs = Vec::new();
    let mut advisory_non_capacity_jobs = Vec::new();
    for job in jobs {
        if job.status() == "completed" && matches!(job.conclusion(), Some("success" | "skipped")) {
            continue;
        }
        let is_advisory =
            advisory_job_names.contains(job.name()) && !required_job_names.contains(job.name());
        if job.is_unacquired_hosted_runner_cancellation() {
            let evidence = UnacquiredRunnerJobEvidence {
                job_id: job.id(),
                job_name: job.name().to_string(),
                labels: job.labels().to_vec(),
                runner_id: job.runner_id().unwrap_or(0),
                runner_name: job.runner_name().unwrap_or("").to_string(),
                steps_count: job.steps().len(),
                created_at: job.created_at().map(str::to_string),
                started_at: job.started_at().map(str::to_string),
                completed_at: job.completed_at().map(str::to_string),
                queued_duration_secs: job.queued_duration_secs(),
            };
            if is_advisory {
                advisory_unacquired_jobs.push(evidence);
            } else {
                required_unacquired_jobs.push(evidence);
            }
        } else {
            let summary = ObservedJobFailureSummary {
                job_id: job.id(),
                job_name: job.name().to_string(),
                status: job.status().to_string(),
                conclusion: job.conclusion().unwrap_or("absent").to_string(),
                runner_id: job.runner_id(),
                runner_name: job.runner_name().map(str::to_string),
                steps_count: job.steps().len(),
            };
            if is_advisory {
                advisory_non_capacity_jobs.push(summary);
            } else {
                required_non_capacity_jobs.push(summary);
            }
        }
    }
    let eligible_retry_conclusion = matches!(run_conclusion, Some("failure" | "cancelled"));
    let eligible_advisory_conclusion =
        matches!(run_conclusion, Some("failure" | "cancelled" | "timed_out"));

    if !required_non_capacity_jobs.is_empty() {
        let mut non_capacity_jobs = required_non_capacity_jobs;
        non_capacity_jobs.extend(advisory_non_capacity_jobs);
        let mut unacquired_jobs = required_unacquired_jobs;
        unacquired_jobs.extend(advisory_unacquired_jobs);
        return GithubWorkflowFailureClassification::GenuineFailure {
            non_capacity_jobs,
            unacquired_jobs,
        };
    }

    if !required_unacquired_jobs.is_empty() {
        if eligible_retry_conclusion {
            return GithubWorkflowFailureClassification::UnacquiredHostedRunnerCapacity {
                jobs: required_unacquired_jobs,
            };
        }
        let mut unacquired_jobs = required_unacquired_jobs;
        unacquired_jobs.extend(advisory_unacquired_jobs);
        return GithubWorkflowFailureClassification::GenuineFailure {
            non_capacity_jobs: advisory_non_capacity_jobs,
            unacquired_jobs,
        };
    }

    let has_advisory_failure =
        !advisory_non_capacity_jobs.is_empty() || !advisory_unacquired_jobs.is_empty();
    let all_required_observed_ok = required_job_names.iter().all(|req| {
        jobs.iter().any(|j| {
            j.name() == req && j.status() == "completed" && j.conclusion() == Some("success")
        })
    });
    if eligible_advisory_conclusion && has_advisory_failure && all_required_observed_ok {
        return GithubWorkflowFailureClassification::AdvisoryOnlyFlake {
            advisory_jobs: advisory_non_capacity_jobs,
            unacquired_advisory_jobs: advisory_unacquired_jobs,
        };
    }

    GithubWorkflowFailureClassification::GenuineFailure {
        non_capacity_jobs: advisory_non_capacity_jobs,
        unacquired_jobs: advisory_unacquired_jobs,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HostedRunnerRetryAttemptRecord {
    pub workflow: String,
    pub run_id: u64,
    pub failed_attempt: u32,
    pub run_conclusion: String,
    pub classification: &'static str,
    pub action: &'static str,
    pub retry_number: Option<u32>,
    pub max_retries: u32,
    pub backoff_ms: Option<u64>,
    pub expected_next_attempt: Option<u32>,
    pub recovered_attempt: Option<u32>,
    pub url: String,
    pub unacquired_jobs: Vec<UnacquiredRunnerJobEvidence>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostedRunnerRetryLog {
    attempts: Vec<HostedRunnerRetryAttemptRecord>,
    exhausted: bool,
}
impl HostedRunnerRetryLog {
    pub fn attempts(&self) -> &[HostedRunnerRetryAttemptRecord] {
        &self.attempts
    }
    pub fn retries_triggered(&self) -> usize {
        self.attempts
            .iter()
            .filter(|record| record.action == "rerun_requested")
            .count()
    }
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }
    fn mark_recovered(&mut self, workflow: &str, run_id: u64, recovered_attempt: u32) {
        for record in &mut self.attempts {
            if record.workflow == workflow && record.run_id == run_id {
                record.recovered_attempt = Some(recovered_attempt);
            }
        }
    }
    pub fn to_evidence_json(
        &self,
        policy: HostedRunnerRetryPolicy,
        source_head: &str,
        accepted_base: &str,
    ) -> serde_json::Value {
        serde_json::json!({
            "schema": "decapod.github-runner-capacity-retries.v1",
            "policy": {
                "max_retries": policy.max_retries,
                "initial_backoff_ms": u64::try_from(policy.initial_backoff.as_millis()).unwrap_or(u64::MAX),
                "max_backoff_ms": u64::try_from(policy.max_backoff.as_millis()).unwrap_or(u64::MAX),
            },
            "source_head": source_head,
            "accepted_base": accepted_base,
            "retries_triggered": self.retries_triggered(),
            "exhausted": self.exhausted,
            "attempts": self.attempts,
        })
    }
}

#[derive(Clone, Debug)]
pub struct ImportedPipeline {
    pub organization: String,
    pub pipeline: String,
    pub pipeline_id: String,
    pub workflows: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct SourceRunPlan {
    pub github_workflows: Vec<String>,
    pub buildkite_pipelines: Vec<ImportedPipeline>,
    /// Required provider job display names per GitHub workflow (from the accepted catalog).
    pub required_github_jobs: BTreeMap<String, BTreeSet<String>>,
    /// Accepted-base advisory job display names per GitHub workflow (disjoint from required jobs).
    pub advisory_github_jobs: BTreeMap<String, BTreeSet<String>>,
}
impl SourceRunPlan {
    fn validate(&self) -> Result<()> {
        let mut paths = BTreeSet::new();
        ensure(
            self.github_workflows.len() <= 64,
            "source GitHub workflow plan oversized",
        )?;
        for path in &self.github_workflows {
            github::workflow_name(path)?;
            ensure(paths.insert(path), "duplicate source workflow")?;
        }
        let mut pipelines = BTreeSet::new();
        ensure(
            (!self.github_workflows.is_empty() || !self.buildkite_pipelines.is_empty())
                && self.buildkite_pipelines.len() <= 64,
            "source workflow plan missing or oversized",
        )?;
        let mut total = 0;
        for pipeline in &self.buildkite_pipelines {
            ensure(
                slug(&pipeline.organization)
                    && slug(&pipeline.pipeline)
                    && uuid(&pipeline.pipeline_id)
                    && !pipeline.workflows.is_empty()
                    && pipelines.insert((&pipeline.organization, &pipeline.pipeline)),
                "invalid duplicate imported pipeline",
            )?;
            let mut workflows = BTreeSet::new();
            for path in &pipeline.workflows {
                github::workflow_name(path)?;
                ensure(workflows.insert(path), "duplicate imported source workflow")?;
                total += 1;
            }
        }
        ensure(total <= 64, "imported workflow plan oversized")
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct GithubRunIdentity {
    run_id: u64,
    attempt: u32,
}
impl GithubRunIdentity {
    pub fn run_id(&self) -> u64 {
        self.run_id
    }
    pub fn run_attempt(&self) -> u32 {
        self.attempt
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct ImportedBuildIdentity {
    build: buildkite::PublicBuild,
    id: String,
}
impl ImportedBuildIdentity {
    pub fn build(&self) -> &buildkite::PublicBuild {
        &self.build
    }
    pub fn build_id(&self) -> &str {
        &self.id
    }
}
/// Opaque in-process terminal metadata. It cannot be deserialized or converted
/// into an execution receipt. The source importer still verifies every job.
#[derive(Debug)]
pub struct TerminalSourceRuns {
    source_binding: String,
    plan_binding: String,
    github: BTreeMap<String, GithubRunIdentity>,
    github_advisory_warnings: BTreeMap<String, Vec<AdvisoryJobWarning>>,
    buildkite: BTreeMap<(String, String, String), ImportedBuildIdentity>,
}
impl TerminalSourceRuns {
    pub fn github(&self, workflow: &str) -> Option<&GithubRunIdentity> {
        self.github.get(workflow)
    }
    pub fn allows_advisory_workflow_conclusion(&self, workflow: &str) -> bool {
        self.github_advisory_warnings
            .get(workflow)
            .is_some_and(|warnings| !warnings.is_empty())
    }
    pub fn advisory_warnings(&self) -> &BTreeMap<String, Vec<AdvisoryJobWarning>> {
        &self.github_advisory_warnings
    }
    pub fn buildkite(
        &self,
        organization: &str,
        pipeline: &str,
        workflow: &str,
    ) -> Option<&ImportedBuildIdentity> {
        self.buildkite
            .get(&(organization.into(), pipeline.into(), workflow.into()))
    }
    /// Re-discover the complete exact-S set to detect reruns, replacement builds,
    /// changed workflow bindings, and provider/base/tag/ref movement.
    pub fn recheck(
        &self,
        runner: &mut impl Runner,
        reader: &mut impl buildkite::PublicReader,
        snapshot: &snapshot::PreparedSnapshot,
        plan: &SourceRunPlan,
        budget: &Budget<'_>,
    ) -> Result<()> {
        plan.validate()?;
        ensure(
            self.source_binding == source_binding(snapshot)?
                && self.plan_binding == plan_binding(plan),
            "terminal source set belongs to another plan/snapshot",
        )?;
        let mut state = PollState::default();
        ensure(
            poll(runner, reader, snapshot, plan, &mut state, budget)?,
            "source suite no longer terminal",
        )?;
        ensure(
            state.github == self.github
                && state.github_advisory_warnings == self.github_advisory_warnings
                && state.buildkite == self.buildkite,
            "source run/attempt/build changed after collection",
        )?;
        provider::verify_remote_binding(runner, snapshot, budget)
    }
}
fn source_binding(snapshot: &snapshot::PreparedSnapshot) -> Result<String> {
    let request =
        serde_json::to_vec(snapshot.request()).map_err(|_| invalid("invalid snapshot request"))?;
    Ok(hash(
        &[snapshot.transport_head().as_bytes(), &request].concat(),
    ))
}
fn plan_binding(plan: &SourceRunPlan) -> String {
    let rows: Vec<_> = plan
        .buildkite_pipelines
        .iter()
        .map(|p| (&p.organization, &p.pipeline, &p.pipeline_id, &p.workflows))
        .collect();
    hash(
        &serde_json::to_vec(&(
            &plan.github_workflows,
            rows,
            &plan.required_github_jobs,
            &plan.advisory_github_jobs,
        ))
        .expect("string plan serializes"),
    )
}
#[derive(Default)]
struct PollState {
    github: BTreeMap<String, GithubRunIdentity>,
    github_successful: BTreeSet<String>,
    github_advisory_warnings: BTreeMap<String, Vec<AdvisoryJobWarning>>,
    github_retries_used: BTreeMap<String, u32>,
    github_awaiting_attempt: BTreeMap<String, u32>,
    buildkite: BTreeMap<(String, String, String), ImportedBuildIdentity>,
}
#[derive(Deserialize)]
struct CommitStatus {
    id: u64,
    target_url: Option<String>,
}
#[derive(Deserialize)]
struct CommitCheck {
    id: u64,
    head_sha: String,
    details_url: Option<String>,
}
#[derive(Deserialize)]
struct CommitChecks {
    total_count: usize,
    check_runs: Vec<CommitCheck>,
}
fn get<T: serde::de::DeserializeOwned>(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    path: &str,
    budget: &Budget<'_>,
) -> Result<T> {
    let bytes = checked(runner, provider::gh_spec(snapshot.root(), path), budget)?;
    serde_json::from_slice(&bytes).map_err(|_| invalid("commit build discovery schema mismatch"))
}
/// No URL from status content is requested. Only exact fixed-host route numbers
/// are retained, then the existing sealed public reader constructs its own URL.
fn build_number(url: &str, pipeline: &ImportedPipeline) -> Option<u64> {
    let prefix = format!(
        "https://buildkite.com/{}/{}/builds/",
        pipeline.organization, pipeline.pipeline
    );
    let suffix = url.strip_prefix(&prefix)?;
    // GitHub's native Buildkite checks link to a job within its build page.
    // Retain only the build locator; job identity is authenticated separately.
    let value = match suffix.split_once('#') {
        Some((number, job)) if uuid(job) => number,
        Some(_) => return None,
        None => suffix,
    };
    if value.is_empty() || value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok().filter(|n| *n > 0)
}
fn locators(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    budget: &Budget<'_>,
) -> Result<BTreeSet<String>> {
    let mut urls = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for page in 1..=20 {
        let rows: Vec<CommitStatus> = get(
            runner,
            snapshot,
            &format!(
                "{}/commits/{}/statuses?per_page=100&page={page}",
                snapshot.request().repository.api(),
                snapshot.transport_head()
            ),
            budget,
        )?;
        ensure(rows.len() <= 100, "oversized commit status page")?;
        let count = rows.len();
        for row in rows {
            ensure(
                row.id > 0 && ids.insert(row.id),
                "duplicate commit status pagination",
            )?;
            if let Some(url) = row.target_url {
                ensure(url.len() <= 2048, "oversized commit status locator")?;
                urls.insert(url);
            }
        }
        if count < 100 {
            break;
        }
        ensure(page < 20, "commit status pagination incomplete")?;
    }
    let mut ids = BTreeSet::new();
    let mut total = None;
    for page in 1..=20 {
        let rows: CommitChecks = get(
            runner,
            snapshot,
            &format!(
                "{}/commits/{}/check-runs?filter=all&per_page=100&page={page}",
                snapshot.request().repository.api(),
                snapshot.transport_head()
            ),
            budget,
        )?;
        ensure(
            rows.total_count <= 2000
                && rows.check_runs.len() <= 100
                && total.is_none_or(|n| n == rows.total_count),
            "commit check pagination changed or oversized",
        )?;
        total = Some(rows.total_count);
        for row in rows.check_runs {
            ensure(
                row.id > 0 && ids.insert(row.id) && row.head_sha == snapshot.transport_head(),
                "commit check foreign source or duplicate pagination",
            )?;
            if let Some(url) = row.details_url {
                ensure(url.len() <= 2048, "oversized commit check locator")?;
                urls.insert(url);
            }
        }
        ensure(ids.len() <= rows.total_count, "commit check count mismatch")?;
        if ids.len() == rows.total_count {
            break;
        }
        ensure(page < 20, "commit check pagination incomplete")?;
    }
    Ok(urls)
}
fn poll(
    runner: &mut impl Runner,
    reader: &mut impl buildkite::PublicReader,
    snapshot: &snapshot::PreparedSnapshot,
    plan: &SourceRunPlan,
    state: &mut PollState,
    budget: &Budget<'_>,
) -> Result<bool> {
    poll_inner(runner, reader, snapshot, plan, state, None, budget)
}

fn format_github_failure_target(
    snapshot: &snapshot::PreparedSnapshot,
    path: &str,
    run: &github::GithubWorkflowStatus,
) -> String {
    format!(
        "workflow={path} run={} attempt={} status={} conclusion={} url=https://github.com/{}/actions/runs/{}/attempts/{}",
        run.run_id(),
        run.run_attempt(),
        run.status(),
        run.conclusion().unwrap_or("absent"),
        snapshot.request().repository.full_name(),
        run.run_id(),
        run.run_attempt(),
    )
}

fn format_unacquired_jobs(jobs: &[UnacquiredRunnerJobEvidence]) -> String {
    jobs.iter()
        .map(|job| match job.queued_duration_secs {
            Some(secs) => format!(
                "{} (job_id={}, runner_id={}, steps={}, queued={}s)",
                job.job_name, job.job_id, job.runner_id, job.steps_count, secs
            ),
            None => format!(
                "{} (job_id={}, runner_id={}, steps={})",
                job.job_name, job.job_id, job.runner_id, job.steps_count
            ),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_non_capacity_jobs(jobs: &[ObservedJobFailureSummary]) -> String {
    jobs.iter()
        .map(|job| {
            format!(
                "{} (job_id={}, conclusion={}, runner_id={:?}, steps={})",
                job.job_name, job.job_id, job.conclusion, job.runner_id, job.steps_count
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn poll_inner(
    runner: &mut impl Runner,
    reader: &mut impl buildkite::PublicReader,
    snapshot: &snapshot::PreparedSnapshot,
    plan: &SourceRunPlan,
    state: &mut PollState,
    mut retry_context: Option<(HostedRunnerRetryPolicy, &mut HostedRunnerRetryLog)>,
    budget: &Budget<'_>,
) -> Result<bool> {
    budget.remaining()?;
    let mut complete = true;
    for path in &plan.github_workflows {
        // The terminal barrier always re-reads every workflow with fresh state.
        if state.github_successful.contains(path) {
            continue;
        }
        let Some(run) = github::discover_workflow_status(runner, snapshot, path, budget)? else {
            ensure(
                !state.github.contains_key(path),
                "previously discovered GitHub run disappeared",
            )?;
            complete = false;
            continue;
        };
        let identity = GithubRunIdentity {
            run_id: run.run_id(),
            attempt: run.run_attempt(),
        };
        if let Some(&expected_attempt) = state.github_awaiting_attempt.get(path) {
            let previous = state
                .github
                .get(path)
                .ok_or_else(|| invalid("missing previous GitHub run before capacity retry"))?;
            ensure(
                identity.run_id == previous.run_id,
                "GitHub run/attempt changed while polling",
            )?;
            if identity.attempt == previous.attempt {
                // Provider eventual consistency: rerun was accepted, waiting for
                // GitHub to surface the new attempt number.
                complete = false;
                continue;
            }
            ensure(
                identity.attempt == expected_attempt,
                "GitHub run/attempt changed while polling",
            )?;
            state.github_awaiting_attempt.remove(path);
            state.github.insert(path.clone(), identity);
        } else {
            ensure(
                state.github.get(path).is_none_or(|old| old == &identity),
                "GitHub run/attempt changed while polling",
            )?;
            state.github.insert(path.clone(), identity);
        }
        if run.status() == "completed" {
            if run.conclusion() != Some("success") {
                let target = format_github_failure_target(snapshot, path, &run);
                let empty_set = BTreeSet::new();
                let required_jobs = plan.required_github_jobs.get(path).unwrap_or(&empty_set);
                let advisory_jobs_policy =
                    plan.advisory_github_jobs.get(path).unwrap_or(&empty_set);
                if retry_context.is_none() && advisory_jobs_policy.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("source GitHub workflow completed without success: {target}"),
                    ));
                }
                if !matches!(
                    run.conclusion(),
                    Some("failure" | "cancelled" | "timed_out")
                ) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("source GitHub workflow completed without success: {target}"),
                    ));
                }
                let jobs = run.read_jobs(runner, snapshot, budget)?;
                match classify_github_workflow_failure_with_policy(
                    run.conclusion(),
                    &jobs,
                    required_jobs,
                    advisory_jobs_policy,
                ) {
                    GithubWorkflowFailureClassification::AdvisoryOnlyFlake {
                        advisory_jobs,
                        unacquired_advisory_jobs,
                    } => {
                        let mut warnings = Vec::new();
                        for job in &advisory_jobs {
                            warnings.push(AdvisoryJobWarning {
                                workflow: path.clone(),
                                run_id: run.run_id(),
                                run_attempt: run.run_attempt(),
                                job_id: job.job_id,
                                job_name: job.job_name.clone(),
                                status: job.status.clone(),
                                conclusion: job.conclusion.clone(),
                                unacquired_runner: false,
                                steps_count: job.steps_count,
                            });
                        }
                        for job in &unacquired_advisory_jobs {
                            warnings.push(AdvisoryJobWarning {
                                workflow: path.clone(),
                                run_id: run.run_id(),
                                run_attempt: run.run_attempt(),
                                job_id: job.job_id,
                                job_name: job.job_name.clone(),
                                status: "completed".into(),
                                conclusion: "cancelled".into(),
                                unacquired_runner: true,
                                steps_count: job.steps_count,
                            });
                        }
                        if retry_context.is_some() {
                            let summary: Vec<String> = warnings
                                .iter()
                                .map(|w| {
                                    format!(
                                        "{} (job_id={}, conclusion={}, unacquired_runner={}, steps={})",
                                        w.job_name,
                                        w.job_id,
                                        w.conclusion,
                                        w.unacquired_runner,
                                        w.steps_count
                                    )
                                })
                                .collect();
                            eprintln!(
                                "GitHub Actions validation: stage=advisory_job_warning workflow={path} run={} attempt={} advisory_jobs=[{}]",
                                run.run_id(),
                                run.run_attempt(),
                                summary.join(", "),
                            );
                        }
                        state
                            .github_advisory_warnings
                            .insert(path.clone(), warnings);
                    }
                    GithubWorkflowFailureClassification::GenuineFailure {
                        non_capacity_jobs,
                        unacquired_jobs,
                    } => {
                        let detail = if non_capacity_jobs.is_empty() {
                            format!("source GitHub workflow completed without success: {target}")
                        } else if unacquired_jobs.is_empty() {
                            format!(
                                "source GitHub workflow completed without success: {target}; failing_jobs=[{}]",
                                format_non_capacity_jobs(&non_capacity_jobs)
                            )
                        } else {
                            format!(
                                "source GitHub workflow completed without success (mixed genuine failure not masked by unacquired runner cancellation): {target}; failing_jobs=[{}]; unacquired_jobs=[{}]",
                                format_non_capacity_jobs(&non_capacity_jobs),
                                format_unacquired_jobs(&unacquired_jobs)
                            )
                        };
                        return Err(io::Error::new(io::ErrorKind::InvalidData, detail));
                    }
                    GithubWorkflowFailureClassification::UnacquiredHostedRunnerCapacity {
                        jobs: unacquired_jobs,
                    } => {
                        let Some((policy, retry_log)) = retry_context.as_mut() else {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "source GitHub workflow completed without success: {target}"
                                ),
                            ));
                        };
                        let retries_used =
                            state.github_retries_used.get(path).copied().unwrap_or(0);
                        let run_url = format!(
                            "https://github.com/{}/actions/runs/{}/attempts/{}",
                            snapshot.request().repository.full_name(),
                            run.run_id(),
                            run.run_attempt()
                        );
                        let job_summary = format_unacquired_jobs(&unacquired_jobs);
                        if retries_used >= policy.max_retries {
                            retry_log.exhausted = true;
                            retry_log.attempts.push(HostedRunnerRetryAttemptRecord {
                                workflow: path.clone(),
                                run_id: run.run_id(),
                                failed_attempt: run.run_attempt(),
                                run_conclusion: run.conclusion().unwrap_or("absent").to_string(),
                                classification: "unacquired_hosted_runner_capacity",
                                action: "retries_exhausted",
                                retry_number: None,
                                max_retries: policy.max_retries,
                                backoff_ms: None,
                                expected_next_attempt: None,
                                recovered_attempt: None,
                                url: run_url,
                                unacquired_jobs,
                            });
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "{HOSTED_RUNNER_CAPACITY_EXHAUSTED_CODE}: {target}; unacquired_jobs=[{job_summary}]; retries_used={retries_used}/{}",
                                    policy.max_retries
                                ),
                            ));
                        }
                        let next_attempt = run
                            .run_attempt()
                            .checked_add(1)
                            .ok_or_else(|| invalid("GitHub run attempt overflow"))?;
                        // Recheck cancellation/deadline, accepted target, and exact
                        // remote candidate binding before every automatic rerun.
                        budget.remaining()?;
                        verify_pending_accepted_target(runner, snapshot, budget)?;
                        provider::verify_remote_binding(runner, snapshot, budget)?;
                        let backoff = policy.backoff_for_retry(retries_used);
                        let backoff_ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX);
                        let retry_number = retries_used + 1;
                        eprintln!(
                            "GitHub Actions validation: stage=hosted_runner_capacity_retry workflow={path} run={} failed_attempt={} retry={retry_number}/{} backoff_ms={backoff_ms} unacquired_jobs=[{job_summary}]",
                            run.run_id(),
                            run.run_attempt(),
                            policy.max_retries,
                        );
                        if !backoff.is_zero() {
                            budget.wait(backoff)?;
                        }
                        github::rerun_workflow_failed_jobs(runner, snapshot, &run, budget)?;
                        state.github_retries_used.insert(path.clone(), retry_number);
                        state
                            .github_awaiting_attempt
                            .insert(path.clone(), next_attempt);
                        retry_log.attempts.push(HostedRunnerRetryAttemptRecord {
                            workflow: path.clone(),
                            run_id: run.run_id(),
                            failed_attempt: run.run_attempt(),
                            run_conclusion: run.conclusion().unwrap_or("absent").to_string(),
                            classification: "unacquired_hosted_runner_capacity",
                            action: "rerun_requested",
                            retry_number: Some(retry_number),
                            max_retries: policy.max_retries,
                            backoff_ms: Some(backoff_ms),
                            expected_next_attempt: Some(next_attempt),
                            recovered_attempt: None,
                            url: run_url,
                            unacquired_jobs,
                        });
                        complete = false;
                        continue;
                    }
                }
            }
            if let Some((_, retry_log)) = retry_context.as_mut()
                && state.github_retries_used.get(path).copied().unwrap_or(0) > 0
            {
                retry_log.mark_recovered(path, run.run_id(), run.run_attempt());
            }
            state.github_successful.insert(path.clone());
        } else {
            complete = false;
        }
    }
    // Once every required workflow has an independently bound native build,
    // poll those public envelopes directly. These are locators, never cached
    // execution states. TerminalSourceRuns::recheck uses a fresh PollState, so
    // the final barrier always rediscovers the exact-S registry and rejects
    // replaced, missing or additional builds before accepting this set.
    let discovered = plan.buildkite_pipelines.iter().all(|pipeline| {
        pipeline.workflows.iter().all(|workflow| {
            state.buildkite.contains_key(&(
                pipeline.organization.clone(),
                pipeline.pipeline.clone(),
                workflow.clone(),
            ))
        })
    });
    let urls = if discovered {
        None
    } else {
        Some(locators(runner, snapshot, budget)?)
    };
    for pipeline in &plan.buildkite_pipelines {
        let numbers: BTreeSet<_> = if let Some(urls) = &urls {
            urls.iter()
                .filter_map(|url| build_number(url, pipeline))
                .collect()
        } else {
            pipeline
                .workflows
                .iter()
                .map(|workflow| {
                    state.buildkite[&(
                        pipeline.organization.clone(),
                        pipeline.pipeline.clone(),
                        workflow.clone(),
                    )]
                        .build
                        .number()
                })
                .collect()
        };
        let mut found = BTreeMap::new();
        let builds: Vec<_> = numbers
            .into_iter()
            .map(|number| {
                buildkite::PublicBuild::new(&pipeline.organization, &pipeline.pipeline, number)
            })
            .collect::<Result<_>>()?;
        for batch in builds.chunks(buildkite::PUBLIC_READ_CONCURRENCY) {
            let statuses = buildkite::discover_build_statuses(
                reader,
                batch,
                snapshot,
                &pipeline.pipeline_id,
                budget,
            )?;
            for status in statuses {
                // An open PR also emits provider-native pull_request builds for
                // this same head. Their fully authenticated event cannot satisfy
                // or replace the independently required workspace push execution.
                if status.trigger_event() != "push" {
                    continue;
                }
                if !pipeline
                    .workflows
                    .iter()
                    .any(|w| w == status.workflow_path())
                {
                    continue;
                }
                ensure(
                    found
                        .insert(status.workflow_path().to_owned(), status)
                        .is_none(),
                    "multiple imported builds for one exact snapshot workflow",
                )?;
            }
        }
        for workflow in &pipeline.workflows {
            let key = (
                pipeline.organization.clone(),
                pipeline.pipeline.clone(),
                workflow.clone(),
            );
            let Some(build) = found.remove(workflow) else {
                ensure(
                    !state.buildkite.contains_key(&key),
                    "previously discovered imported build disappeared",
                )?;
                complete = false;
                continue;
            };
            let identity = ImportedBuildIdentity {
                build: build.build().clone(),
                id: build.build_id().into(),
            };
            ensure(
                state.buildkite.get(&key).is_none_or(|old| old == &identity),
                "imported workflow build identity changed while polling",
            )?;
            state.buildkite.insert(key, identity);
            let target = format!(
                "workflow={workflow} build={} uuid={} state={} blocked={} url=https://buildkite.com/{}/{}/builds/{}",
                build.build().number(),
                build.build_id(),
                build.state(),
                build.blocked(),
                pipeline.organization,
                pipeline.pipeline,
                build.build().number(),
            );
            if build.blocked() || build.state() == "blocked" {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("source Buildkite build is blocked: {target}"),
                ));
            }
            match build.state() {
                "passed" => {}
                "creating" | "scheduled" | "running" | "started" | "failing" | "canceling" => {
                    complete = false
                }
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("source Buildkite workflow completed without success: {target}"),
                    ));
                }
            }
        }
    }
    Ok(complete)
}

fn verify_pending_accepted_target(
    runner: &mut impl Runner,
    pending: &snapshot::PreparedSnapshot,
    budget: &Budget<'_>,
) -> Result<()> {
    let request = pending.request();
    let current = snapshot::accepted_target(
        runner,
        pending.root(),
        &request.repository,
        &request.accepted_base_ref,
        budget,
    )?;
    ensure(
        current.as_deref() == Some(request.accepted_base.as_str()),
        "STALE_ACCEPTED_BASE: the accepted target moved during source preflight; synchronize the candidate and rerun validation",
    )
}

/// Bounded inline poll-loop heartbeat callback invoked synchronously while
/// waiting on remote source runs (`INV-DAEMONLESS`: zero background threads or
/// daemons) (#2907).
pub struct PollLeaseHeartbeat<'a> {
    interval: Duration,
    last_renewed: Option<Instant>,
    renew: Box<dyn FnMut() -> io::Result<()> + 'a>,
}

impl<'a> PollLeaseHeartbeat<'a> {
    /// Renew at most once every 5 minutes during active remote CI waits.
    pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(300);

    pub fn new<F>(interval: Duration, renew: F) -> Self
    where
        F: FnMut() -> io::Result<()> + 'a,
    {
        Self {
            interval,
            last_renewed: None,
            renew: Box::new(renew),
        }
    }

    pub fn maybe_renew(&mut self) -> io::Result<()> {
        let due = self
            .last_renewed
            .is_none_or(|prev| prev.elapsed() >= self.interval);
        if !due {
            return Ok(());
        }
        (self.renew)()?;
        self.last_renewed = Some(Instant::now());
        Ok(())
    }
}

/// Wait for the complete planned source suite to reach terminal success.
/// One deadline covers all workflows, calls, bounded capacity retries, and sleeps.
/// Authorization errors and genuine job failures are returned immediately without
/// retry; only strictly verified unacquired hosted-runner capacity cancellations
/// may trigger a bounded exact-candidate workflow rerun.
pub fn wait_for_source_runs(
    runner: &mut impl Runner,
    reader: &mut impl buildkite::PublicReader,
    snapshot: &snapshot::PreparedSnapshot,
    plan: &SourceRunPlan,
    interval: Duration,
    budget: &Budget<'_>,
) -> Result<TerminalSourceRuns> {
    let mut retry_log = HostedRunnerRetryLog::default();
    wait_for_source_runs_with_retry_policy(
        runner,
        reader,
        snapshot,
        plan,
        interval,
        HostedRunnerRetryPolicy::default(),
        &mut retry_log,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn wait_for_source_runs_with_retry_policy(
    runner: &mut impl Runner,
    reader: &mut impl buildkite::PublicReader,
    snapshot: &snapshot::PreparedSnapshot,
    plan: &SourceRunPlan,
    interval: Duration,
    retry_policy: HostedRunnerRetryPolicy,
    retry_log: &mut HostedRunnerRetryLog,
    budget: &Budget<'_>,
) -> Result<TerminalSourceRuns> {
    wait_for_source_runs_with_retry_policy_and_heartbeat(
        runner,
        reader,
        snapshot,
        plan,
        interval,
        retry_policy,
        retry_log,
        None,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn wait_for_source_runs_with_retry_policy_and_heartbeat(
    runner: &mut impl Runner,
    reader: &mut impl buildkite::PublicReader,
    snapshot: &snapshot::PreparedSnapshot,
    plan: &SourceRunPlan,
    interval: Duration,
    retry_policy: HostedRunnerRetryPolicy,
    retry_log: &mut HostedRunnerRetryLog,
    mut lease_heartbeat: Option<&mut PollLeaseHeartbeat<'_>>,
    budget: &Budget<'_>,
) -> Result<TerminalSourceRuns> {
    plan.validate()?;
    retry_policy.validate()?;
    ensure(
        (Duration::from_secs(1)..=Duration::from_secs(60)).contains(&interval),
        "invalid metadata poll interval",
    )?;
    provider::verify_remote_binding(runner, snapshot, budget)?;
    let mut state = PollState::default();
    let mut next_target_check = Instant::now() + ACCEPTED_TARGET_RECHECK_INTERVAL;
    loop {
        if Instant::now() >= next_target_check {
            verify_pending_accepted_target(runner, snapshot, budget)?;
            next_target_check = Instant::now() + ACCEPTED_TARGET_RECHECK_INTERVAL;
        }
        let requests_before = budget.public_github_requests()?;
        if poll_inner(
            runner,
            reader,
            snapshot,
            plan,
            &mut state,
            Some((retry_policy, retry_log)),
            budget,
        )? {
            break;
        }
        // Inline, daemonless task lease heartbeat renewal while remote CI runs
        // are still in progress (#2907; INV-DAEMONLESS: zero background threads).
        if let Some(heartbeat) = lease_heartbeat.as_deref_mut() {
            heartbeat.maybe_renew()?;
        }
        // Pace only a poll that actually used the anonymous GitHub reader.
        // Direct Buildkite envelope polling keeps its existing interval.
        budget.wait_for_public_github_poll(requests_before, interval)?;
    }
    let result = TerminalSourceRuns {
        source_binding: source_binding(snapshot)?,
        plan_binding: plan_binding(plan),
        github: state.github,
        github_advisory_warnings: state.github_advisory_warnings,
        buildkite: state.buildkite,
    };
    result.recheck(runner, reader, snapshot, plan, budget)?;
    Ok(result)
}

#[cfg(test)]
mod tests;
