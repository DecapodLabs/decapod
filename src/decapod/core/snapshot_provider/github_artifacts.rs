//! Authenticated raw-file handoff: public provider metadata authenticates ZIP
//! bytes materialized by a supported host integration. No token exchange and no
//! caller-supplied success JSON. Exact producer-job mapping is separately proven
//! by the frozen upload-step contract and source-execution manifest.
use super::artifact_archive::ArtifactFiles;
use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::Read;
const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
#[derive(Debug)]
pub struct GithubArtifactSelection {
    pub repository: Repository,
    pub repository_id: u64,
    pub run_id: u64,
    /// Current workflow run attempt observed on the provider (rechecked to detect concurrent reruns).
    pub run_attempt: u32,
    /// Exact attempt on which the producer job executed (`1..=run_attempt`),
    /// allowing verified per-job custody across `gh run rerun --failed` mixed attempts (#2870).
    pub job_run_attempt: Option<u32>,
    pub head_sha: String,
    pub branch: String,
    pub artifact_id: u64,
    pub artifact_name: String,
}
impl GithubArtifactSelection {
    pub fn effective_job_run_attempt(&self) -> u32 {
        self.job_run_attempt.unwrap_or(self.run_attempt)
    }
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct Repo {
    id: u64,
    full_name: String,
}
#[derive(Debug, Deserialize)]
struct Run {
    id: u64,
    run_attempt: u32,
    head_sha: String,
    head_branch: String,
    repository: Repo,
    head_repository: Repo,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ArtifactRun {
    id: u64,
    repository_id: u64,
    head_repository_id: u64,
    head_branch: String,
    head_sha: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct Metadata {
    id: u64,
    node_id: String,
    name: String,
    size_in_bytes: u64,
    url: String,
    archive_download_url: String,
    expired: bool,
    digest: String,
    workflow_run: ArtifactRun,
}
fn get<T: serde::de::DeserializeOwned>(
    runner: &mut impl Runner,
    root: &Path,
    path: &str,
    budget: &Budget<'_>,
) -> Result<T> {
    let bytes = checked(runner, super::provider::gh_spec(root, path), budget)?;
    serde_json::from_slice(&bytes).map_err(|_| invalid("GitHub artifact API schema mismatch"))
}
fn verify_run(
    runner: &mut impl Runner,
    root: &Path,
    s: &GithubArtifactSelection,
    budget: &Budget<'_>,
) -> Result<()> {
    let r: Run = get(
        runner,
        root,
        &format!("{}/actions/runs/{}", s.repository.api(), s.run_id),
        budget,
    )?;
    ensure(
        r.id == s.run_id
            && r.run_attempt == s.run_attempt
            && r.head_sha == s.head_sha
            && r.head_branch == s.branch
            && r.repository.id == s.repository_id
            && r.head_repository.id == s.repository_id
            && r.repository.full_name == s.repository.full_name()
            && r.head_repository.full_name == s.repository.full_name(),
        "GitHub artifact current run/attempt/source mismatch",
    )
}
fn metadata(
    runner: &mut impl Runner,
    root: &Path,
    s: &GithubArtifactSelection,
    budget: &Budget<'_>,
) -> Result<Metadata> {
    let path = format!("{}/actions/artifacts/{}", s.repository.api(), s.artifact_id);
    let m: Metadata = get(runner, root, &path, budget)?;
    validate_metadata(&m, s)?;
    Ok(m)
}
fn validate_metadata(m: &Metadata, s: &GithubArtifactSelection) -> Result<()> {
    let path = format!("{}/actions/artifacts/{}", s.repository.api(), s.artifact_id);
    ensure(
        m.id == s.artifact_id
            && m.name == s.artifact_name
            && !m.node_id.is_empty()
            && !m.expired
            && m.size_in_bytes > 0
            && m.size_in_bytes <= MAX_ARCHIVE
            && m.url == format!("https://api.github.com/{path}")
            && m.archive_download_url == format!("https://api.github.com/{path}/zip"),
        "GitHub artifact identity/availability mismatch",
    )?;
    let r = &m.workflow_run;
    ensure(
        r.id == s.run_id
            && r.repository_id == s.repository_id
            && r.head_repository_id == s.repository_id
            && r.head_sha == s.head_sha
            && r.head_branch == s.branch,
        "GitHub artifact source-run mismatch",
    )?;
    ensure(
        m.digest.strip_prefix("sha256:").is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }),
        "GitHub artifact lacks authenticated SHA256",
    )?;
    Ok(())
}
fn artifact_zip_spec(
    root: &Path,
    selection: &GithubArtifactSelection,
    expected_bytes: u64,
    budget: &Budget<'_>,
) -> Result<CommandSpec> {
    let mut spec = super::provider::gh_spec(
        root,
        &format!(
            "{}/actions/artifacts/{}/zip",
            selection.repository.api(),
            selection.artifact_id
        ),
    );
    spec.provider_request = Some(ProviderRequest::GithubArtifactZip {
        repository: selection.repository.clone(),
        artifact_id: selection.artifact_id,
        expected_bytes: expected_bytes as usize,
    });
    spec.authorize_provider_read()?;
    budget.remaining()?;
    Ok(spec)
}

pub(crate) fn retryable_zip_transport_error(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

fn retry_zip_transport(
    runner: &mut impl Runner,
    spec: &CommandSpec,
    budget: &Budget<'_>,
    first: Result<Reply>,
) -> Result<Reply> {
    match first {
        Err(error) if retryable_zip_transport_error(&error) => {
            budget.remaining()?;
            runner.execute(spec, budget)
        }
        result => result,
    }
}

fn verify_zip_reply(
    reply: Reply,
    selection: &GithubArtifactSelection,
    expected_bytes: u64,
    expected_digest: &str,
    budget: &Budget<'_>,
) -> Result<ArtifactFiles> {
    match reply.exit_code {
        0 => {}
        2 => {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "configured GitHub artifact download was cancelled",
            ));
        }
        4 => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "configured GitHub CLI authentication is required for the artifact",
            ));
        }
        exit_code => {
            return Err(io::Error::other(format!(
                "configured GitHub artifact download failed (exit code {exit_code})"
            )));
        }
    }
    ensure(
        reply.stdout.len() as u64 == expected_bytes,
        "downloaded archive size mismatch",
    )?;
    ArtifactFiles::verified(
        format!(
            "github:{}/runs/{}/attempts/{}/artifacts/{}",
            selection.repository.full_name(),
            selection.run_id,
            selection.effective_job_run_attempt(),
            selection.artifact_id
        ),
        expected_digest,
        &reply.stdout,
        budget,
    )
}

pub(crate) type DownloadedArtifactOutcome =
    Result<Option<(GithubArtifactSelection, String, u64, ArtifactFiles)>>;

fn download_zip_verified(
    runner: &mut impl Runner,
    root: &Path,
    selection: &GithubArtifactSelection,
    expected_bytes: u64,
    expected_digest: &str,
    budget: &Budget<'_>,
) -> Result<ArtifactFiles> {
    let spec = artifact_zip_spec(root, selection, expected_bytes, budget)?;
    let first = runner.execute(&spec, budget);
    let reply = retry_zip_transport(runner, &spec, budget, first)?;
    verify_zip_reply(reply, selection, expected_bytes, expected_digest, budget)
}

/// Download a single metadata-authenticated raw ZIP using the configured official
/// GitHub CLI/host runner. No extraction, caller-chosen URL, credential handoff,
/// or fallback after authentication failure. The CLI owns its documented redirect
/// behavior; its authorization seal explicitly does not claim host-pinned redirects.
pub fn download(
    runner: &mut impl Runner,
    root: &Path,
    selection: &GithubArtifactSelection,
    budget: &Budget<'_>,
) -> Result<ArtifactFiles> {
    validate_selection(selection)?;
    verify_run(runner, root, selection, budget)?;
    let before = metadata(runner, root, selection, budget)?;
    let files = download_zip_verified(
        runner,
        root,
        selection,
        before.size_in_bytes,
        &before.digest,
        budget,
    )?;
    ensure(
        metadata(runner, root, selection, budget)? == before,
        "GitHub artifact changed during download",
    )?;
    verify_run(runner, root, selection, budget)?;
    Ok(files)
}
fn validate_selection(selection: &GithubArtifactSelection) -> Result<()> {
    let job_attempt = selection.effective_job_run_attempt();
    ensure(
        selection.repository_id > 0
            && selection.run_id > 0
            && selection.run_attempt > 0
            && job_attempt > 0
            && job_attempt <= selection.run_attempt
            && selection.artifact_id > 0
            && oid(&selection.head_sha)
            && branch(&format!("refs/heads/{}", selection.branch))
            && !selection.artifact_name.is_empty()
            && selection.artifact_name.len() <= 512
            && !selection.artifact_name.chars().any(char::is_control),
        "invalid expected GitHub artifact binding",
    )
}
/// Reads one ordinary local file without following a final symlink. The file's
/// exact compressed bytes must match independently fetched provider metadata,
/// before bounded in-memory ZIP parsing. The current run attempt is rechecked.
pub fn verify_handoff(
    runner: &mut impl Runner,
    root: &Path,
    selection: &GithubArtifactSelection,
    archive_path: &Path,
    budget: &Budget<'_>,
) -> Result<ArtifactFiles> {
    validate_selection(selection)?;
    verify_run(runner, root, selection, budget)?;
    let before = metadata(runner, root, selection, budget)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = opts.open(archive_path)?;
    let meta = file.metadata()?;
    ensure(
        meta.is_file() && meta.len() == before.size_in_bytes,
        "handoff is not exact-sized regular archive",
    )?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(1024 * 1024));
    let mut chunk = [0u8; 65536];
    loop {
        budget.remaining()?;
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        ensure(
            bytes.len() as u64 + n as u64 <= before.size_in_bytes,
            "handoff archive grew during read",
        )?;
        bytes.extend_from_slice(&chunk[..n]);
    }
    ensure(
        bytes.len() as u64 == before.size_in_bytes,
        "handoff archive truncated",
    )?;
    let files = ArtifactFiles::verified(
        format!(
            "github:{}/runs/{}/attempts/{}/artifacts/{}",
            selection.repository.full_name(),
            selection.run_id,
            selection.effective_job_run_attempt(),
            selection.artifact_id
        ),
        &before.digest,
        &bytes,
        budget,
    )?;
    ensure(
        metadata(runner, root, selection, budget)? == before,
        "GitHub artifact changed during import",
    )?;
    verify_run(runner, root, selection, budget)?;
    Ok(files)
}

/// Observed job metadata inside a provider-fetched, complete workflow inventory.
/// This is a locator/context view, not execution evidence or an exit status.
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct GithubObservedStep {
    name: String,
    number: u64,
    status: String,
    conclusion: Option<String>,
}
impl GithubObservedStep {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn number(&self) -> u64 {
        self.number
    }
    pub fn status(&self) -> &str {
        &self.status
    }
    pub fn conclusion(&self) -> Option<&str> {
        self.conclusion.as_deref()
    }
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct GithubObservedJob {
    id: u64,
    run_id: u64,
    run_attempt: u32,
    head_sha: String,
    name: String,
    status: String,
    conclusion: Option<String>,
    #[serde(default)]
    runner_id: Option<u64>,
    #[serde(default)]
    runner_name: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    started_at: Option<String>,
    #[serde(default)]
    completed_at: Option<String>,
    steps: Vec<GithubObservedStep>,
}
impl GithubObservedJob {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn run_attempt(&self) -> u32 {
        self.run_attempt
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn status(&self) -> &str {
        &self.status
    }
    pub fn conclusion(&self) -> Option<&str> {
        self.conclusion.as_deref()
    }
    pub fn runner_id(&self) -> Option<u64> {
        self.runner_id
    }
    pub fn runner_name(&self) -> Option<&str> {
        self.runner_name.as_deref()
    }
    pub fn labels(&self) -> &[String] {
        &self.labels
    }
    pub fn created_at(&self) -> Option<&str> {
        self.created_at.as_deref()
    }
    pub fn started_at(&self) -> Option<&str> {
        self.started_at.as_deref()
    }
    pub fn completed_at(&self) -> Option<&str> {
        self.completed_at.as_deref()
    }
    pub fn steps(&self) -> &[GithubObservedStep] {
        &self.steps
    }
    /// Strict predicate identifying a GitHub-hosted runner capacity cancellation
    /// before any runner acquired the job: terminal `cancelled`, `runner_id` is
    /// `0`/absent, `runner_name` is empty/absent, zero executed steps, and not a
    /// `self-hosted` runner label. Any acquired job (`runner_id != 0` or non-empty
    /// `runner_name`) or any job with executed steps returns `false`.
    pub fn is_unacquired_hosted_runner_cancellation(&self) -> bool {
        self.status == "completed"
            && self.conclusion.as_deref() == Some("cancelled")
            && self.runner_id.unwrap_or(0) == 0
            && self.runner_name.as_deref().unwrap_or("").trim().is_empty()
            && self.steps.is_empty()
            && !self
                .labels
                .iter()
                .any(|label| label.eq_ignore_ascii_case("self-hosted"))
    }
    /// Elapsed seconds between `created_at` and `completed_at` when both are
    /// valid RFC 3339 timestamps with `completed_at >= created_at`.
    pub fn queued_duration_secs(&self) -> Option<u64> {
        let created = time::OffsetDateTime::parse(
            self.created_at.as_deref()?,
            &time::format_description::well_known::Rfc3339,
        )
        .ok()?;
        let completed = time::OffsetDateTime::parse(
            self.completed_at.as_deref()?,
            &time::format_description::well_known::Rfc3339,
        )
        .ok()?;
        let delta = completed - created;
        u64::try_from(delta.whole_seconds()).ok()
    }
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct WorkflowMetadata {
    id: u64,
    path: String,
    state: String,
    url: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct DiscoveryRun {
    id: u64,
    run_attempt: u32,
    workflow_id: u64,
    path: String,
    head_sha: String,
    head_branch: String,
    event: String,
    status: String,
    conclusion: Option<String>,
    repository: Repo,
    head_repository: Repo,
}
#[derive(Deserialize)]
struct DiscoveryRuns {
    total_count: usize,
    workflow_runs: Vec<DiscoveryRun>,
}
#[derive(Deserialize)]
struct DiscoveryJobs {
    total_count: usize,
    jobs: Vec<GithubObservedJob>,
}
#[derive(Deserialize)]
struct DiscoveryArtifacts {
    total_count: usize,
    artifacts: Vec<Metadata>,
}
/// Minted only by bounded provider reads for an independently prepared snapshot.
#[derive(Debug)]
pub struct GithubWorkflowInventory {
    repository: Repository,
    run: DiscoveryRun,
    jobs: Vec<GithubObservedJob>,
    artifacts: Vec<Metadata>,
}
impl GithubWorkflowInventory {
    pub fn repository(&self) -> &Repository {
        &self.repository
    }
    pub fn repository_id(&self) -> u64 {
        self.run.repository.id
    }
    pub fn run_id(&self) -> u64 {
        self.run.id
    }
    pub fn run_attempt(&self) -> u32 {
        self.run.run_attempt
    }
    pub fn workflow_id(&self) -> u64 {
        self.run.workflow_id
    }
    pub fn workflow_path(&self) -> &str {
        &self.run.path
    }
    pub fn status(&self) -> &str {
        &self.run.status
    }
    pub fn conclusion(&self) -> Option<&str> {
        self.run.conclusion.as_deref()
    }
    pub fn jobs(&self) -> &[GithubObservedJob] {
        &self.jobs
    }
    pub fn artifact_names(&self) -> impl Iterator<Item = &str> {
        self.artifacts.iter().map(|a| a.name.as_str())
    }
    /// Recheck incomplete upload metadata from the same authenticated attempt.
    /// Keep the original artifact inventory and reject changes to other job evidence.
    pub(crate) fn recheck_incomplete_uploads(
        &mut self,
        runner: &mut impl Runner,
        root: &Path,
        required_job_names: &BTreeSet<String>,
        upload_name: &str,
        budget: &Budget<'_>,
    ) -> Result<()> {
        let pending: BTreeSet<_> = self
            .jobs
            .iter()
            .filter(|job| {
                let mut uploads = job.steps.iter().filter(|step| step.name == upload_name);
                let first = uploads.next();
                required_job_names.contains(&job.name)
                    && job.status == "completed"
                    && job.conclusion.as_deref() == Some("success")
                    && uploads.next().is_none()
                    && first.is_none_or(|step| step.status != "completed")
            })
            .map(|job| job.id)
            .collect();
        if pending.is_empty() {
            return Ok(());
        }

        let current = read_jobs(runner, root, &self.repository, &self.run, budget)?;
        ensure(
            self.jobs.len() == current.len()
                && self.jobs.iter().zip(&current).all(|(before, after)| {
                    before == after
                        || (pending.contains(&before.id)
                            && confirms_upload(before, after, upload_name))
                }),
            "GitHub jobs changed beyond confirming incomplete custody uploads",
        )?;
        self.jobs = current;
        Ok(())
    }

    fn resolve_artifact(&self, name: &str) -> Result<Option<(GithubArtifactSelection, &Metadata)>> {
        self.resolve_artifact_for_attempt(name, self.run.run_attempt)
    }

    fn resolve_artifact_for_attempt(
        &self,
        name: &str,
        job_run_attempt: u32,
    ) -> Result<Option<(GithubArtifactSelection, &Metadata)>> {
        ensure(
            job_run_attempt > 0 && job_run_attempt <= self.run.run_attempt,
            "GitHub job attempt outside authenticated workflow run attempts",
        )?;
        let rows: Vec<_> = self.artifacts.iter().filter(|a| a.name == name).collect();
        ensure(rows.len() <= 1, "ambiguous GitHub artifact name")?;
        let Some(&m) = rows.first() else {
            return Ok(None);
        };
        let selection = GithubArtifactSelection {
            repository: self.repository.clone(),
            repository_id: self.run.repository.id,
            run_id: self.run.id,
            run_attempt: self.run.run_attempt,
            job_run_attempt: Some(job_run_attempt),
            head_sha: self.run.head_sha.clone(),
            branch: self.run.head_branch.clone(),
            artifact_id: m.id,
            artifact_name: m.name.clone(),
        };
        validate_selection(&selection)?;
        validate_metadata(m, &selection)?;
        Ok(Some((selection, m)))
    }

    /// Artifact metadata does not carry job ID/attempt. Reviewed unique upload
    /// naming, actual required upload step, and inner producer manifests must
    /// bind the selection to the exact job and its authenticated attempt before use.
    pub fn artifact_selection(&self, name: &str) -> Result<Option<GithubArtifactSelection>> {
        Ok(self.resolve_artifact(name)?.map(|(selection, _)| selection))
    }

    /// Resolve a GitHub artifact bound to a specific verified job attempt
    /// (`1..=self.run_attempt()`) within the same immutable `(run_id, head_sha)` (#2870).
    pub fn artifact_selection_for_attempt(
        &self,
        name: &str,
        job_run_attempt: u32,
    ) -> Result<Option<GithubArtifactSelection>> {
        Ok(self
            .resolve_artifact_for_attempt(name, job_run_attempt)?
            .map(|(selection, _)| selection))
    }

    pub fn artifact_snapshot(&self, name: &str) -> Result<Option<(u64, String, u64)>> {
        Ok(self.resolve_artifact(name)?.map(|(selection, meta)| {
            (
                selection.artifact_id,
                meta.digest.clone(),
                meta.size_in_bytes,
            )
        }))
    }

    /// Download and SHA-256 verify an artifact using metadata already authenticated
    /// by `discover_workflow`, avoiding per-artifact `verify_run`/`metadata` RPCs.
    /// Callers must still re-verify `discover_workflow` after batch collection.
    pub fn download_artifact(
        &self,
        runner: &mut impl Runner,
        root: &Path,
        name: &str,
        budget: &Budget<'_>,
    ) -> Result<Option<(GithubArtifactSelection, String, u64, ArtifactFiles)>> {
        let Some((selection, meta)) = self.resolve_artifact(name)? else {
            return Ok(None);
        };
        let files = download_zip_verified(
            runner,
            root,
            &selection,
            meta.size_in_bytes,
            &meta.digest,
            budget,
        )?;
        Ok(Some((
            selection,
            meta.digest.clone(),
            meta.size_in_bytes,
            files,
        )))
    }

    /// Batch-download and SHA-256 verify artifacts resolved from the discovered
    /// workflow inventory, preserving input order and per-artifact isolation.
    pub fn download_artifacts_batch(
        &self,
        runner: &mut impl Runner,
        root: &Path,
        names: &[&str],
        budget: &Budget<'_>,
    ) -> Vec<DownloadedArtifactOutcome> {
        let requests: Vec<(&str, u32)> = names
            .iter()
            .map(|&name| (name, self.run.run_attempt))
            .collect();
        self.download_artifacts_batch_for_attempts(runner, root, &requests, budget)
    }

    /// Batch-download and SHA-256 verify artifacts resolved from the discovered
    /// workflow inventory, binding each artifact's custody origin to its exact
    /// verified producer job `run_attempt` (`1..=self.run_attempt()`) (#2870).
    pub fn download_artifacts_batch_for_attempts(
        &self,
        runner: &mut impl Runner,
        root: &Path,
        requests: &[(&str, u32)],
        budget: &Budget<'_>,
    ) -> Vec<DownloadedArtifactOutcome> {
        enum Entry<'a> {
            Skip(Box<DownloadedArtifactOutcome>),
            Fetch {
                selection: GithubArtifactSelection,
                meta: &'a Metadata,
                spec: Box<CommandSpec>,
            },
        }
        let mut entries = Vec::with_capacity(requests.len());
        for &(name, job_attempt) in requests {
            match self.resolve_artifact_for_attempt(name, job_attempt) {
                Ok(None) => entries.push(Entry::Skip(Box::new(Ok(None)))),
                Ok(Some((selection, meta))) => {
                    match artifact_zip_spec(root, &selection, meta.size_in_bytes, budget) {
                        Ok(spec) => entries.push(Entry::Fetch {
                            selection,
                            meta,
                            spec: Box::new(spec),
                        }),
                        Err(err) => entries.push(Entry::Skip(Box::new(Err(err)))),
                    }
                }
                Err(err) => entries.push(Entry::Skip(Box::new(Err(err)))),
            }
        }
        let specs: Vec<&CommandSpec> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Fetch { spec, .. } => Some(spec.as_ref()),
                Entry::Skip(_) => None,
            })
            .collect();
        let mut replies = if specs.is_empty() {
            Vec::new()
        } else {
            runner.execute_batch(&specs, budget)
        }
        .into_iter();
        entries
            .into_iter()
            .map(|entry| match entry {
                Entry::Skip(res) => *res,
                Entry::Fetch {
                    selection,
                    meta,
                    spec,
                } => {
                    let first = replies
                        .next()
                        .unwrap_or_else(|| Err(invalid("batch runner returned too few replies")));
                    let reply = retry_zip_transport(runner, &spec, budget, first)?;
                    let files = verify_zip_reply(
                        reply,
                        &selection,
                        meta.size_in_bytes,
                        &meta.digest,
                        budget,
                    )?;
                    Ok(Some((
                        selection,
                        meta.digest.clone(),
                        meta.size_in_bytes,
                        files,
                    )))
                }
            })
            .collect()
    }
}
fn terminal_shape(status: &str, conclusion: Option<&str>) -> Result<()> {
    ensure(
        matches!(
            status,
            "queued" | "in_progress" | "completed" | "waiting" | "requested" | "pending"
        ),
        "unknown GitHub execution status",
    )?;
    ensure(
        if status == "completed" {
            conclusion.is_some_and(|c| {
                matches!(
                    c,
                    "success"
                        | "failure"
                        | "neutral"
                        | "cancelled"
                        | "skipped"
                        | "timed_out"
                        | "action_required"
                        | "stale"
                        | "startup_failure"
                )
            })
        } else {
            conclusion.is_none()
        },
        "GitHub terminal status/conclusion mismatch",
    )
}
pub(super) fn workflow_name(path: &str) -> Result<&str> {
    let name = path
        .strip_prefix(".github/workflows/")
        .ok_or_else(|| invalid("source workflow path required"))?;
    ensure(
        !name.is_empty()
            && name.len() <= 200
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            && (name.ends_with(".yml") || name.ends_with(".yaml"))
            && !name.contains(".."),
        "invalid authored workflow filename",
    )?;
    Ok(name)
}
fn check_discovered_run(
    run: &DiscoveryRun,
    s: &snapshot::PreparedSnapshot,
    w: &WorkflowMetadata,
) -> Result<()> {
    ensure(
        run.id > 0
            && run.run_attempt > 0
            && run.workflow_id == w.id
            && run.path == w.path
            && run.head_sha == s.transport_head()
            && run.head_branch
                == s.request()
                    .transport_ref()
                    .trim_start_matches("refs/heads/")
            && run.event == "push"
            && run.repository.id > 0
            && run.repository == run.head_repository
            && run.repository.full_name == s.request().repository.full_name(),
        "discovered GitHub run does not bind snapshot/workflow/repository",
    )?;
    terminal_shape(&run.status, run.conclusion.as_deref())
}
fn page_total(expected: &mut Option<usize>, actual: usize, len: usize, max: usize) -> Result<()> {
    ensure(
        actual <= max && expected.is_none_or(|n| n == actual) && len <= 100,
        "provider inventory pagination changed or exceeded bound",
    )?;
    *expected = Some(actual);
    Ok(())
}
/// Official GitHub workflow-file lookup, exact-S push-run discovery, full current
/// attempt job list and full run artifact inventory. No guessed IDs and no caller
/// success JSON. A missing run returns None so the caller can poll its deadline.
/// Caller separately invokes verify_remote_binding before/finally for S/H/T/B/tags.
/// Run-only metadata for polling. It proves identity/status, never source execution.
#[derive(Debug)]
pub struct GithubWorkflowStatus {
    run: DiscoveryRun,
    workflow: WorkflowMetadata,
}
impl GithubWorkflowStatus {
    pub fn run_id(&self) -> u64 {
        self.run.id
    }
    pub fn run_attempt(&self) -> u32 {
        self.run.run_attempt
    }
    pub fn workflow_path(&self) -> &str {
        &self.run.path
    }
    pub fn status(&self) -> &str {
        &self.run.status
    }
    pub fn conclusion(&self) -> Option<&str> {
        self.run.conclusion.as_deref()
    }
    /// Read the exact attempt's authenticated job list for failure classification
    /// without downloading artifacts or mutating provider state.
    pub fn read_jobs(
        &self,
        runner: &mut impl Runner,
        snapshot: &snapshot::PreparedSnapshot,
        budget: &Budget<'_>,
    ) -> Result<Vec<GithubObservedJob>> {
        check_discovered_run(&self.run, snapshot, &self.workflow)?;
        read_jobs(
            runner,
            snapshot.root(),
            &snapshot.request().repository,
            &self.run,
            budget,
        )
    }
}

/// Request a bounded GitHub Actions workflow rerun for the exact verified run
/// identity bound to `snapshot`. Only called after strict job-level verification
/// proves the terminal attempt failed exclusively due to unacquired hosted-runner
/// capacity cancellations and remote candidate/base bindings were re-verified.
pub fn rerun_workflow(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    status: &GithubWorkflowStatus,
    budget: &Budget<'_>,
) -> Result<()> {
    rerun_workflow_inner(runner, snapshot, status, false, budget)
}

/// Request a bounded GitHub Actions failed-jobs-only rerun (`POST .../rerun-failed-jobs`)
/// for the exact verified run identity bound to `snapshot`, preserving prior-attempt
/// passing jobs on the same immutable `(run_id, head_sha)` (#2870).
pub fn rerun_workflow_failed_jobs(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    status: &GithubWorkflowStatus,
    budget: &Budget<'_>,
) -> Result<()> {
    rerun_workflow_inner(runner, snapshot, status, true, budget)
}

fn rerun_workflow_inner(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    status: &GithubWorkflowStatus,
    failed_jobs_only: bool,
    budget: &Budget<'_>,
) -> Result<()> {
    budget.remaining()?;
    check_discovered_run(&status.run, snapshot, &status.workflow)?;
    let request = snapshot.request();
    let authorization = if failed_jobs_only {
        read_authorization::AuthorizedGithubWorkflowRerun::new_failed_jobs(
            snapshot.root().to_path_buf(),
            request.repository.clone(),
            status.workflow_path().to_string(),
            status.run_id(),
            status.run_attempt(),
            snapshot.transport_head().to_string(),
            request.transport_ref(),
            request.accepted_base.clone(),
        )?
    } else {
        read_authorization::AuthorizedGithubWorkflowRerun::new(
            snapshot.root().to_path_buf(),
            request.repository.clone(),
            status.workflow_path().to_string(),
            status.run_id(),
            status.run_attempt(),
            snapshot.transport_head().to_string(),
            request.transport_ref(),
            request.accepted_base.clone(),
        )?
    };
    let spec = authorization.command();
    spec.authorize_github_workflow_rerun()?;
    let reply = captured(runner, &spec, budget)?;
    match reply.exit_code {
        0 => Ok(()),
        2 => Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "configured GitHub workflow rerun was cancelled",
        )),
        4 => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "configured GitHub CLI authentication is required to rerun workflow",
        )),
        exit_code => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "GitHub workflow rerun failed: workflow={} run={} failed_attempt={} exit_code={exit_code}",
                status.workflow_path(),
                status.run_id(),
                status.run_attempt()
            ),
        )),
    }
}
pub fn discover_workflow_status(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    workflow_path: &str,
    budget: &Budget<'_>,
) -> Result<Option<GithubWorkflowStatus>> {
    let filename = workflow_name(workflow_path)?;
    let root = snapshot.root();
    let repo = &snapshot.request().repository;
    let workflow: WorkflowMetadata = get(
        runner,
        root,
        &format!("{}/actions/workflows/{filename}", repo.api()),
        budget,
    )?;
    if workflow.state != "active" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "required workflow '{workflow_path}' is inactive (state={}, id={})",
                workflow.state, workflow.id
            ),
        ));
    }
    let expected_url = format!(
        "https://api.github.com/{}/actions/workflows/{}",
        repo.api(),
        workflow.id
    );
    if workflow.id == 0 || workflow.path != workflow_path || workflow.url != expected_url {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "workflow filename resolution mismatch for '{workflow_path}' (resolved_path={}, id={})",
                workflow.path, workflow.id
            ),
        ));
    }
    let branch = snapshot
        .request()
        .transport_ref()
        .trim_start_matches("refs/heads/")
        .to_string();
    let mut runs = Vec::new();
    let mut total = None;
    for page in 1..=10 {
        let result: DiscoveryRuns = get(
            runner,
            root,
            &format!(
                "{}/actions/workflows/{}/runs?head_sha={}&event=push&branch={}&per_page=100&page={page}",
                repo.api(),
                workflow.id,
                snapshot.transport_head(),
                encode_path(&branch)
            ),
            budget,
        )?;
        page_total(
            &mut total,
            result.total_count,
            result.workflow_runs.len(),
            1000,
        )?;
        runs.extend(result.workflow_runs);
        ensure(
            runs.len() <= result.total_count,
            "run inventory exceeds total",
        )?;
        if runs.len() == result.total_count {
            break;
        }
        ensure(page < 10, "run inventory incomplete")?;
    }
    ensure(
        runs.len() <= 1,
        "multiple exact snapshot workflow runs are ambiguous",
    )?;
    let Some(run) = runs.pop() else {
        return Ok(None);
    };
    check_discovered_run(&run, snapshot, &workflow)?;
    Ok(Some(GithubWorkflowStatus { run, workflow }))
}

fn read_jobs(
    runner: &mut impl Runner,
    root: &Path,
    repo: &Repository,
    run: &DiscoveryRun,
    budget: &Budget<'_>,
) -> Result<Vec<GithubObservedJob>> {
    let mut jobs = Vec::new();
    let mut total = None;
    for page in 1..=20 {
        let result: DiscoveryJobs = get(
            runner,
            root,
            &format!(
                "{}/actions/runs/{}/attempts/{}/jobs?per_page=100&page={page}",
                repo.api(),
                run.id,
                run.run_attempt
            ),
            budget,
        )?;
        page_total(&mut total, result.total_count, result.jobs.len(), 2000)?;
        jobs.extend(result.jobs);
        ensure(
            jobs.len() <= result.total_count,
            "job inventory exceeds total",
        )?;
        if jobs.len() == result.total_count {
            break;
        }
        ensure(page < 20, "job inventory incomplete")?;
    }
    let mut ids = std::collections::BTreeSet::new();
    for job in &jobs {
        ensure(
            job.id > 0
                && ids.insert(job.id)
                && job.run_id == run.id
                && job.run_attempt >= 1
                && job.run_attempt <= run.run_attempt
                && job.head_sha == run.head_sha
                && !job.name.is_empty(),
            "job identity does not bind exact run attempt",
        )?;
        terminal_shape(&job.status, job.conclusion.as_deref())?;
        let mut number = 0;
        for step in &job.steps {
            ensure(
                step.number > number && !step.name.is_empty(),
                "unordered/duplicate/missing step identity",
            )?;
            number = step.number;
            terminal_shape(&step.status, step.conclusion.as_deref())?;
        }
    }
    Ok(jobs)
}

fn confirms_upload(
    before: &GithubObservedJob,
    after: &GithubObservedJob,
    upload_name: &str,
) -> bool {
    let original = before.steps.iter().find(|step| step.name == upload_name);
    let mut uploads = after.steps.iter().filter(|step| step.name == upload_name);
    before.id == after.id
        && before.run_attempt == after.run_attempt
        && before.name == after.name
        && before.status == after.status
        && before.conclusion == after.conclusion
        && uploads.next().is_some_and(|step| {
            step.status == "completed"
                && step.conclusion.as_deref() == Some("success")
                && original.is_none_or(|original| original.number == step.number)
        })
        && uploads.next().is_none()
        && before
            .steps
            .iter()
            .filter(|step| step.name != upload_name)
            .eq(after.steps.iter().filter(|step| step.name != upload_name))
}

/// Collect one full inventory after polling. Never writes evidence directories.
pub fn discover_workflow(
    runner: &mut impl Runner,
    snapshot: &snapshot::PreparedSnapshot,
    workflow_path: &str,
    budget: &Budget<'_>,
) -> Result<Option<GithubWorkflowInventory>> {
    let Some(GithubWorkflowStatus { run, workflow }) =
        discover_workflow_status(runner, snapshot, workflow_path, budget)?
    else {
        return Ok(None);
    };
    let root = snapshot.root();
    let repo = &snapshot.request().repository;
    let jobs = read_jobs(runner, root, repo, &run, budget)?;
    let mut artifacts = Vec::new();
    let mut total = None;
    for page in 1..=20 {
        let result: DiscoveryArtifacts = get(
            runner,
            root,
            &format!(
                "{}/actions/runs/{}/artifacts?per_page=100&page={page}",
                repo.api(),
                run.id
            ),
            budget,
        )?;
        page_total(&mut total, result.total_count, result.artifacts.len(), 2000)?;
        artifacts.extend(result.artifacts);
        ensure(
            artifacts.len() <= result.total_count,
            "artifact inventory exceeds total",
        )?;
        if artifacts.len() == result.total_count {
            break;
        }
        ensure(page < 20, "artifact inventory incomplete")?;
    }
    let mut ids = std::collections::BTreeSet::new();
    for artifact in &artifacts {
        ensure(
            artifact.id > 0
                && ids.insert(artifact.id)
                && artifact.workflow_run.id == run.id
                && artifact.workflow_run.repository_id == run.repository.id
                && artifact.workflow_run.head_repository_id == run.repository.id
                && artifact.workflow_run.head_sha == run.head_sha
                && artifact.workflow_run.head_branch == run.head_branch,
            "artifact inventory contains foreign/duplicate producer",
        )?;
    }
    let fresh: DiscoveryRun = get(
        runner,
        root,
        &format!("{}/actions/runs/{}", repo.api(), run.id),
        budget,
    )?;
    check_discovered_run(&fresh, snapshot, &workflow)?;
    ensure(
        fresh == run,
        "GitHub run/attempt changed during inventory collection",
    )?;
    Ok(Some(GithubWorkflowInventory {
        repository: repo.clone(),
        run,
        jobs,
        artifacts,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    struct Mock {
        run: Value,
        metadata: Value,
        rerun: bool,
        reads: usize,
    }
    impl Runner for Mock {
        fn execute(&mut self, s: &CommandSpec, _: &Budget<'_>) -> Result<Reply> {
            s.authorize_provider_read()?;
            let body = if s.arguments().last().unwrap().contains("/actions/runs/") {
                self.reads += 1;
                let mut r = self.run.clone();
                if self.rerun && self.reads > 1 {
                    r["run_attempt"] = 2.into();
                }
                r
            } else {
                self.metadata.clone()
            };
            Ok(Reply {
                exit_code: 0,
                stdout: serde_json::to_vec(&body).unwrap(),
            })
        }
    }
    fn selection() -> GithubArtifactSelection {
        GithubArtifactSelection {
            repository: Repository::new("org", "repo").unwrap(),
            repository_id: 1,
            run_id: 7,
            run_attempt: 1,
            job_run_attempt: None,
            head_sha: "a".repeat(40),
            branch: "work".into(),
            artifact_id: 9,
            artifact_name: "source-proof".into(),
        }
    }
    fn fixture() -> (tempfile::TempDir, Mock) {
        let s = selection();
        let bytes = super::super::artifact_archive::tests::zip(
            "fmt/preparation/preparation.json",
            b"{}",
            0x8000,
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("handoff.zip"), &bytes).unwrap();
        let r = json!({"id":7,"run_attempt":1,"head_sha":s.head_sha,"head_branch":"work","repository":{"id":1,"full_name":"org/repo"},"head_repository":{"id":1,"full_name":"org/repo"}});
        let a = json!({"id":9,"node_id":"opaque","name":"source-proof","size_in_bytes":bytes.len(),"url":"https://api.github.com/repos/org/repo/actions/artifacts/9","archive_download_url":"https://api.github.com/repos/org/repo/actions/artifacts/9/zip","expired":false,"digest":hash(&bytes),"workflow_run":{"id":7,"repository_id":1,"head_repository_id":1,"head_branch":"work","head_sha":s.head_sha}});
        (
            dir,
            Mock {
                run: r,
                metadata: a,
                rerun: false,
                reads: 0,
            },
        )
    }
    #[test]
    fn raw_handoff_needs_independent_public_metadata() {
        let (d, mut r) = fixture();
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        let f = verify_handoff(
            &mut r,
            d.path(),
            &selection(),
            &d.path().join("handoff.zip"),
            &b,
        )
        .unwrap();
        assert_eq!(f.file("fmt/preparation/preparation.json").unwrap(), b"{}");
        assert_eq!(r.reads, 2);
    }
    #[test]
    fn wrong_attempt_digest_name_and_foreign_download_endpoint_reject() {
        for n in 0..4 {
            let (d, mut r) = fixture();
            match n {
                0 => r.rerun = true,
                1 => r.metadata["digest"] = hash(b"fake").into(),
                2 => r.metadata["name"] = "different".into(),
                _ => r.metadata["archive_download_url"] = "https://evil.invalid/zip".into(),
            };
            let c = Cancellation::default();
            let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
            assert!(
                verify_handoff(
                    &mut r,
                    d.path(),
                    &selection(),
                    &d.path().join("handoff.zip"),
                    &b
                )
                .is_err()
            );
        }
    }
    #[cfg(unix)]
    #[test]
    fn symlink_handoff_rejected() {
        let (d, mut r) = fixture();
        std::os::unix::fs::symlink(d.path().join("handoff.zip"), d.path().join("link.zip"))
            .unwrap();
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        assert!(
            verify_handoff(
                &mut r,
                d.path(),
                &selection(),
                &d.path().join("link.zip"),
                &b
            )
            .is_err()
        );
    }
    fn prepared() -> snapshot::PreparedSnapshot {
        snapshot::PreparedSnapshot::fixture(
            snapshot::SnapshotRequest {
                repository: Repository::new("org", "repo").unwrap(),
                request_id: "11111111-2222-3333-4444-555555555555".into(),
                source_ref: "refs/heads/work".into(),
                source_head: "a".repeat(40),
                source_tree: "c".repeat(40),
                accepted_base: "d".repeat(40),
                accepted_base_ref: "refs/heads/master".into(),
                tags: Default::default(),
            },
            "a".repeat(40),
            "/tmp".into(),
        )
    }
    struct DiscoveryMock {
        bodies: std::collections::BTreeMap<String, Value>,
    }
    impl Runner for DiscoveryMock {
        fn execute(&mut self, s: &CommandSpec, _: &Budget<'_>) -> Result<Reply> {
            s.authorize_provider_read()?;
            let path = s.arguments().last().unwrap();
            let v = self
                .bodies
                .get(path)
                .ok_or_else(|| invalid("unexpected discovery request"))?;
            Ok(Reply {
                exit_code: 0,
                stdout: serde_json::to_vec(v).unwrap(),
            })
        }
    }
    fn discovery_fixture() -> DiscoveryMock {
        let s = prepared();
        let branch = s
            .request()
            .transport_ref()
            .trim_start_matches("refs/heads/")
            .to_string();
        let (_, r) = fixture();
        let mut a = r.metadata;
        a["workflow_run"]["head_branch"] = branch.clone().into();
        let run = json!({"id":7,"run_attempt":1,"workflow_id":99,"path":".github/workflows/ci.yml","event":"push","head_sha":"a".repeat(40),"head_branch":branch,"status":"completed","conclusion":"success","repository":{"id":1,"full_name":"org/repo"},"head_repository":{"id":1,"full_name":"org/repo"}});
        let job = json!({"id":10,"run_id":7,"run_attempt":1,"head_sha":"a".repeat(40),"name":"fmt","status":"completed","conclusion":"success","steps":[{"name":"Run fmt","number":1,"status":"completed","conclusion":"success"},{"name":"Upload source custody","number":2,"status":"completed","conclusion":"success"}]});
        DiscoveryMock {
            bodies: std::collections::BTreeMap::from([
                (
                    "repos/org/repo/actions/workflows/ci.yml".into(),
                    json!({"id":99,"path":".github/workflows/ci.yml","state":"active","url":"https://api.github.com/repos/org/repo/actions/workflows/99"}),
                ),
                (
                    format!(
                        "repos/org/repo/actions/workflows/99/runs?head_sha={}&event=push&branch={}&per_page=100&page=1",
                        s.transport_head(),
                        encode_path(&branch)
                    ),
                    json!({"total_count":1,"workflow_runs":[run.clone()]}),
                ),
                ("repos/org/repo/actions/runs/7".into(), run),
                (
                    "repos/org/repo/actions/runs/7/attempts/1/jobs?per_page=100&page=1".into(),
                    json!({"total_count":1,"jobs":[job]}),
                ),
                (
                    "repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1".into(),
                    json!({"total_count":1,"artifacts":[a]}),
                ),
            ]),
        }
    }
    #[test]
    fn custody_recheck_confirms_only_incomplete_upload_on_the_same_job() {
        let endpoint = "repos/org/repo/actions/runs/7/attempts/1/jobs?per_page=100&page=1";
        let upload_name = "Upload source custody";
        let job_names = BTreeSet::from(["fmt".to_string()]);
        let cancellation = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(3), 1024 * 1024, &cancellation).unwrap();
        for (initial, later) in [
            ("missing", "success"),
            ("pending", "success"),
            ("missing", "missing"),
            ("pending", "foreign-job"),
            ("pending", "foreign-attempt"),
            ("pending", "renumbered-upload"),
            ("pending", "unrelated-change"),
            ("pending", "duplicate"),
            ("pending", "skipped"),
            ("failed", "no-request"),
            ("skipped", "no-request"),
            ("duplicate", "no-request"),
            ("success", "no-request"),
        ] {
            let mut provider = discovery_fixture();
            let snapshot = prepared();
            let successful = provider.bodies[endpoint].clone();
            let mut original = successful.clone();
            let original_steps = original["jobs"][0]["steps"].as_array_mut().unwrap();
            match initial {
                "missing" => {
                    original_steps.pop();
                }
                "pending" => {
                    original_steps[1]["status"] = "in_progress".into();
                    original_steps[1]["conclusion"] = Value::Null;
                }
                "failed" => original_steps[1]["conclusion"] = "failure".into(),
                "skipped" => original_steps[1]["conclusion"] = "skipped".into(),
                "duplicate" => original_steps.push(json!({
                    "name": upload_name, "number": 3, "status": "completed", "conclusion": "success"
                })),
                "success" => {}
                _ => unreachable!(),
            }
            provider.bodies.insert(endpoint.into(), original.clone());
            let mut inventory = discover_workflow(
                &mut provider,
                &snapshot,
                ".github/workflows/ci.yml",
                &budget,
            )
            .unwrap()
            .unwrap();
            let mut next = successful;
            match later {
                "success" => {}
                "missing" => next = original.clone(),
                "foreign-job" => next["jobs"][0]["id"] = 11.into(),
                "foreign-attempt" => next["jobs"][0]["run_attempt"] = 2.into(),
                "renumbered-upload" => next["jobs"][0]["steps"][1]["number"] = 3.into(),
                "unrelated-change" => next["jobs"][0]["steps"][0]["name"] = "Other action".into(),
                "duplicate" => next["jobs"][0]["steps"].as_array_mut().unwrap().push(json!({
                    "name": upload_name, "number": 3, "status": "completed", "conclusion": "success"
                })),
                "skipped" => next["jobs"][0]["steps"][1]["conclusion"] = "skipped".into(),
                "no-request" => {}
                _ => unreachable!(),
            }
            // Only the already pinned exact-attempt jobs resource is available.
            provider.bodies.clear();
            if later != "no-request" {
                provider.bodies.insert(endpoint.into(), next.clone());
            }
            let result = inventory.recheck_incomplete_uploads(
                &mut provider,
                snapshot.root(),
                &job_names,
                upload_name,
                &budget,
            );
            let accepted = matches!(later, "success" | "missing" | "no-request");
            assert_eq!(result.is_ok(), accepted, "{initial} -> {later}: {result:?}");
            let expected = if accepted && later != "no-request" {
                next
            } else {
                original
            };
            let expected: DiscoveryJobs = serde_json::from_value(expected).unwrap();
            assert_eq!(inventory.jobs(), expected.jobs, "{initial} -> {later}");
            assert_eq!(
                inventory
                    .artifact_selection("source-proof")
                    .unwrap()
                    .unwrap()
                    .artifact_id,
                9
            );
        }
    }

    #[test]
    fn exact_workflow_inventory_mints_actual_locators_and_steps() {
        let mut r = discovery_fixture();
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        let i = discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
            .unwrap()
            .unwrap();
        assert_eq!((i.run_id(), i.run_attempt(), i.repository_id()), (7, 1, 1));
        assert_eq!(i.jobs()[0].id(), 10);
        assert_eq!(i.jobs()[0].steps()[1].name(), "Upload source custody");
        assert_eq!(
            i.artifact_selection("source-proof")
                .unwrap()
                .unwrap()
                .artifact_id,
            9
        );
        assert!(i.artifact_selection("missing").unwrap().is_none());
    }
    #[test]
    fn workflow_inventory_rejects_foreign_source_reruns_duplicates_and_missing_pages() {
        for n in 0..8 {
            let mut r = discovery_fixture();
            match n {
                0 => {
                    r.bodies
                        .get_mut("repos/org/repo/actions/workflows/ci.yml")
                        .unwrap()["path"] = ".github/workflows/evil.yml".into()
                }
                1 => {
                    r.bodies.get_mut("repos/org/repo/actions/runs/7").unwrap()["run_attempt"] =
                        2.into()
                }
                2 => {
                    r.bodies
                        .get_mut(
                            "repos/org/repo/actions/runs/7/attempts/1/jobs?per_page=100&page=1",
                        )
                        .unwrap()["jobs"][0]["head_sha"] = "b".repeat(40).into()
                }
                3 => {
                    r.bodies
                        .get_mut(
                            "repos/org/repo/actions/runs/7/attempts/1/jobs?per_page=100&page=1",
                        )
                        .unwrap()["jobs"][0]["steps"][1]["number"] = 1.into()
                }
                4 => {
                    r.bodies
                        .get_mut("repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1")
                        .unwrap()["total_count"] = 2.into()
                }
                5 => {
                    r.bodies
                        .get_mut("repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1")
                        .unwrap()["artifacts"][0]["workflow_run"]["id"] = 8.into()
                }
                6 => {
                    r.bodies
                        .get_mut(
                            "repos/org/repo/actions/runs/7/attempts/1/jobs?per_page=100&page=1",
                        )
                        .unwrap()["jobs"][0]["run_attempt"] = 2.into()
                }
                _ => {
                    let p = r
                        .bodies
                        .keys()
                        .find(|p| p.contains("/runs?"))
                        .unwrap()
                        .clone();
                    let v = r.bodies.get_mut(&p).unwrap();
                    v["total_count"] = 2.into();
                    let run = v["workflow_runs"][0].clone();
                    v["workflow_runs"].as_array_mut().unwrap().push(run);
                }
            }
            let c = Cancellation::default();
            let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
            assert!(
                discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b).is_err(),
                "mutation {n}"
            );
        }
    }
    #[test]
    fn absent_workflow_run_returns_pending_not_success() {
        let mut r = discovery_fixture();
        let p = r
            .bodies
            .keys()
            .find(|p| p.contains("/runs?"))
            .unwrap()
            .clone();
        r.bodies
            .insert(p, json!({"total_count":0,"workflow_runs":[]}));
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        assert!(
            discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
                .unwrap()
                .is_none()
        );
    }
    struct DownloadMock {
        inner: Mock,
        bytes: Vec<u8>,
        fail: bool,
        downloads: usize,
    }
    impl Runner for DownloadMock {
        fn execute(&mut self, spec: &CommandSpec, b: &Budget<'_>) -> Result<Reply> {
            if let Some(ProviderRequest::GithubArtifactZip { expected_bytes, .. }) =
                spec.provider_request()
            {
                spec.authorize_provider_read()?;
                assert_eq!(
                    *expected_bytes as u64,
                    self.inner.metadata["size_in_bytes"].as_u64().unwrap()
                );
                self.downloads += 1;
                return Ok(Reply {
                    exit_code: if self.fail { 4 } else { 0 },
                    stdout: self.bytes.clone(),
                });
            }
            self.inner.execute(spec, b)
        }
    }
    fn download_fixture() -> (tempfile::TempDir, DownloadMock) {
        let (dir, inner) = fixture();
        let bytes = std::fs::read(dir.path().join("handoff.zip")).unwrap();
        (
            dir,
            DownloadMock {
                inner,
                bytes,
                fail: false,
                downloads: 0,
            },
        )
    }
    #[test]
    fn configured_runner_downloads_raw_zip_and_rechecks_current_attempt() {
        let (dir, mut runner) = download_fixture();
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 4096, &c).unwrap();
        let files = download(&mut runner, dir.path(), &selection(), &b).unwrap();
        assert_eq!(
            files.file("fmt/preparation/preparation.json").unwrap(),
            b"{}"
        );
        assert_eq!(runner.downloads, 1);
        assert_eq!(runner.inner.reads, 2);
    }
    #[test]
    fn download_rejects_denial_wrong_size_digest_attempt_and_cancel() {
        for mode in 0..6 {
            let (dir, mut runner) = download_fixture();
            let c = Cancellation::default();
            match mode {
                0 => runner.fail = true,
                1 => runner.bytes.push(1),
                2 => runner.bytes[0] ^= 1,
                3 => runner.inner.rerun = true,
                4 => runner.inner.metadata["digest"] = hash(b"false").into(),
                _ => c.cancel(),
            }
            let b = Budget::new(Duration::from_secs(3), 4096, &c).unwrap();
            let error = download(&mut runner, dir.path(), &selection(), &b).unwrap_err();
            if mode == 0 {
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(runner.downloads, 1);
            }
            if matches!(mode, 1 | 2) {
                assert_eq!(runner.downloads, 1);
            }
            if mode == 5 {
                assert_eq!(error.kind(), io::ErrorKind::Interrupted);
                assert_eq!(runner.downloads, 0);
            }
        }
    }

    #[test]
    fn github_cli_artifact_errors_keep_authentication_and_cancellation_distinct() {
        let cancellation = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(3), 4096, &cancellation).unwrap();
        for (exit_code, kind) in [
            (1, io::ErrorKind::Other),
            (2, io::ErrorKind::Interrupted),
            (4, io::ErrorKind::PermissionDenied),
        ] {
            let result = verify_zip_reply(
                Reply {
                    exit_code,
                    stdout: b"provider-supplied failure detail".to_vec(),
                },
                &selection(),
                1,
                &hash(b""),
                &budget,
            );
            let error = result.unwrap_err();
            assert_eq!(error.kind(), kind);
            assert!(!error.to_string().contains("provider-supplied"));
        }
    }
    #[test]
    fn declared_archive_budget_is_separate_from_metadata_budget() {
        let (dir, mut runner) = download_fixture();
        let c = Cancellation::default();
        runner.bytes = super::super::artifact_archive::tests::zip(
            "synthetic-payload",
            &vec![b'x'; 1024 * 1024],
            0x8000,
        );
        runner.inner.metadata["size_in_bytes"] = runner.bytes.len().into();
        runner.inner.metadata["digest"] = hash(&runner.bytes).into();
        let b = Budget::new(Duration::from_secs(3), 4096, &c).unwrap();
        assert_eq!(
            download(&mut runner, dir.path(), &selection(), &b)
                .unwrap()
                .file("synthetic-payload")
                .unwrap()
                .len(),
            1024 * 1024
        );
    }

    #[test]
    fn inventory_download_uses_discovered_metadata_without_redundant_reads_and_verifies_zip() {
        let zip_bytes = super::super::artifact_archive::tests::zip(
            "fmt/preparation/preparation.json",
            b"{}",
            0x8000,
        );
        let mut r = discovery_fixture();
        let art_path = "repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1";
        let artifacts = r.bodies.get_mut(art_path).unwrap()["artifacts"]
            .as_array_mut()
            .unwrap();
        artifacts[0]["size_in_bytes"] = zip_bytes.len().into();
        artifacts[0]["digest"] = hash(&zip_bytes).into();

        struct ZipRunner {
            discovery: DiscoveryMock,
            zip_bytes: Vec<u8>,
            downloads: usize,
            api_calls_during_download: usize,
        }
        impl Runner for ZipRunner {
            fn execute(&mut self, spec: &CommandSpec, b: &Budget<'_>) -> Result<Reply> {
                if let Some(ProviderRequest::GithubArtifactZip { expected_bytes, .. }) =
                    spec.provider_request()
                {
                    spec.authorize_provider_read()?;
                    assert_eq!(*expected_bytes, self.zip_bytes.len());
                    self.downloads += 1;
                    return Ok(Reply {
                        exit_code: 0,
                        stdout: self.zip_bytes.clone(),
                    });
                }
                self.api_calls_during_download += 1;
                self.discovery.execute(spec, b)
            }
        }

        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        let inventory = discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
            .unwrap()
            .unwrap();

        let mut zip_runner = ZipRunner {
            discovery: r,
            zip_bytes: zip_bytes.clone(),
            downloads: 0,
            api_calls_during_download: 0,
        };
        let (sel, digest, size, files) = inventory
            .download_artifact(&mut zip_runner, Path::new("."), "source-proof", &b)
            .unwrap()
            .unwrap();
        assert_eq!(sel.artifact_id, 9);
        assert_eq!(digest, hash(&zip_bytes));
        assert_eq!(size, zip_bytes.len() as u64);
        assert_eq!(zip_runner.downloads, 1);
        assert_eq!(zip_runner.api_calls_during_download, 0);
        assert_eq!(
            files.file("fmt/preparation/preparation.json").unwrap(),
            b"{}"
        );

        // Tampered ZIP bytes must still fail closed on SHA-256 verification.
        zip_runner.zip_bytes[0] ^= 1;
        assert!(
            inventory
                .download_artifact(&mut zip_runner, Path::new("."), "source-proof", &b)
                .is_err()
        );
    }

    #[test]
    fn download_artifacts_batch_verifies_ordered_outcomes_and_handles_missing() {
        let zip_bytes = super::super::artifact_archive::tests::zip(
            "fmt/preparation/preparation.json",
            b"{}",
            0x8000,
        );
        let mut r = discovery_fixture();
        let art_path = "repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1";
        let artifacts = r.bodies.get_mut(art_path).unwrap()["artifacts"]
            .as_array_mut()
            .unwrap();
        artifacts[0]["size_in_bytes"] = zip_bytes.len().into();
        artifacts[0]["digest"] = hash(&zip_bytes).into();

        struct BatchRunner {
            discovery: DiscoveryMock,
            zip_bytes: Vec<u8>,
            calls: usize,
            transient_failures: usize,
        }
        impl Runner for BatchRunner {
            fn execute(&mut self, spec: &CommandSpec, b: &Budget<'_>) -> Result<Reply> {
                if let Some(ProviderRequest::GithubArtifactZip { artifact_id, .. }) =
                    spec.provider_request()
                {
                    spec.authorize_provider_read()?;
                    assert_eq!(*artifact_id, 9);
                    self.calls += 1;
                    if self.calls <= self.transient_failures {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "fixture timeout"));
                    }
                    return Ok(Reply {
                        exit_code: 0,
                        stdout: self.zip_bytes.clone(),
                    });
                }
                self.discovery.execute(spec, b)
            }
        }
        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        let inventory = discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
            .unwrap()
            .unwrap();
        let mut runner = BatchRunner {
            discovery: r,
            zip_bytes: zip_bytes.clone(),
            calls: 0,
            transient_failures: 1,
        };
        let outcomes = inventory.download_artifacts_batch(
            &mut runner,
            Path::new("."),
            &["missing-artifact", "source-proof"],
            &b,
        );
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes[0].as_ref().unwrap().is_none());
        let (sel, digest, size, files) = outcomes[1].as_ref().unwrap().as_ref().unwrap();
        assert_eq!(sel.artifact_id, 9);
        assert_eq!(digest, &hash(&zip_bytes));
        assert_eq!(*size, zip_bytes.len() as u64);
        assert_eq!(
            files.file("fmt/preparation/preparation.json").unwrap(),
            b"{}"
        );
        assert_eq!(runner.calls, 2);

        runner.calls = 0;
        runner.transient_failures = 2;
        let outcomes =
            inventory.download_artifacts_batch(&mut runner, Path::new("."), &["source-proof"], &b);
        let error = outcomes[0].as_ref().err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert_eq!(runner.calls, 2);
    }

    #[test]
    fn discover_workflow_admits_verified_mixed_attempt_failed_rerun_2870() {
        let mut r = discovery_fixture();
        // Simulate `gh run rerun --failed`: run is now attempt 2, job 10 passed in attempt 1,
        // and job 11 was re-executed and passed in attempt 2 — same run_id=7 and same head_sha.
        let run_path = r
            .bodies
            .keys()
            .find(|p| p.contains("/workflows/99/runs?"))
            .unwrap()
            .clone();
        r.bodies.get_mut(&run_path).unwrap()["workflow_runs"][0]["run_attempt"] = 2.into();
        r.bodies.get_mut("repos/org/repo/actions/runs/7").unwrap()["run_attempt"] = 2.into();

        let sha = "a".repeat(40);
        r.bodies.insert(
            "repos/org/repo/actions/runs/7/attempts/2/jobs?per_page=100&page=1".into(),
            json!({
                "total_count": 2,
                "jobs": [
                    {
                        "id": 10,
                        "run_id": 7,
                        "run_attempt": 1,
                        "head_sha": sha,
                        "name": "fmt",
                        "status": "completed",
                        "conclusion": "success",
                        "steps": [
                            {"name": "Run fmt", "number": 1, "status": "completed", "conclusion": "success"},
                            {"name": "Upload source custody", "number": 2, "status": "completed", "conclusion": "success"}
                        ]
                    },
                    {
                        "id": 11,
                        "run_id": 7,
                        "run_attempt": 2,
                        "head_sha": sha,
                        "name": "clippy",
                        "status": "completed",
                        "conclusion": "success",
                        "steps": [
                            {"name": "Run clippy", "number": 1, "status": "completed", "conclusion": "success"},
                            {"name": "Upload source custody", "number": 2, "status": "completed", "conclusion": "success"}
                        ]
                    }
                ]
            }),
        );

        let c = Cancellation::default();
        let b = Budget::new(Duration::from_secs(3), 1024 * 1024, &c).unwrap();
        let inventory = discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
            .expect("legitimate --failed rerun with mixed attempt 1 & attempt 2 jobs for same (run_id, head_sha) must be admitted")
            .expect("inventory present");
        assert_eq!(inventory.run_attempt(), 2);
        assert_eq!(inventory.jobs().len(), 2);
        assert_eq!(inventory.jobs()[0].run_attempt(), 1);
        assert_eq!(inventory.jobs()[1].run_attempt(), 2);

        // Verify per-job attempt artifact binding & batch download origin isolation:
        // job 10 (attempt 1) binds /attempts/1/ and job 11 (attempt 2) binds /attempts/2/.
        let zip_a1 = super::super::artifact_archive::tests::zip(
            "fmt/preparation/preparation.json",
            b"{\"attempt\":1}",
            0x8000,
        );
        let zip_a2 = super::super::artifact_archive::tests::zip(
            "clippy/preparation/preparation.json",
            b"{\"attempt\":2}",
            0x8000,
        );
        let branch = prepared()
            .request()
            .transport_ref()
            .trim_start_matches("refs/heads/")
            .to_string();
        r.bodies.insert(
            "repos/org/repo/actions/runs/7/artifacts?per_page=100&page=1".into(),
            json!({
                "total_count": 2,
                "artifacts": [
                    {
                        "id": 91,
                        "node_id": "n1",
                        "name": "fmt-a1",
                        "size_in_bytes": zip_a1.len(),
                        "url": "https://api.github.com/repos/org/repo/actions/artifacts/91",
                        "archive_download_url": "https://api.github.com/repos/org/repo/actions/artifacts/91/zip",
                        "expired": false,
                        "digest": hash(&zip_a1),
                        "workflow_run": {"id": 7, "repository_id": 1, "head_repository_id": 1, "head_branch": branch, "head_sha": sha}
                    },
                    {
                        "id": 92,
                        "node_id": "n2",
                        "name": "clippy-a2",
                        "size_in_bytes": zip_a2.len(),
                        "url": "https://api.github.com/repos/org/repo/actions/artifacts/92",
                        "archive_download_url": "https://api.github.com/repos/org/repo/actions/artifacts/92/zip",
                        "expired": false,
                        "digest": hash(&zip_a2),
                        "workflow_run": {"id": 7, "repository_id": 1, "head_repository_id": 1, "head_branch": branch, "head_sha": sha}
                    }
                ]
            }),
        );
        let inventory = discover_workflow(&mut r, &prepared(), ".github/workflows/ci.yml", &b)
            .unwrap()
            .unwrap();
        assert_eq!(
            inventory
                .artifact_selection_for_attempt("fmt-a1", 1)
                .unwrap()
                .unwrap()
                .effective_job_run_attempt(),
            1
        );
        // Out-of-bounds job attempts (0 or > run_attempt=2) MUST fail closed.
        assert!(
            inventory
                .artifact_selection_for_attempt("fmt-a1", 0)
                .is_err()
        );
        assert!(
            inventory
                .artifact_selection_for_attempt("fmt-a1", 3)
                .is_err()
        );

        struct MixedZipRunner {
            discovery: DiscoveryMock,
            zips: std::collections::BTreeMap<u64, Vec<u8>>,
        }
        impl Runner for MixedZipRunner {
            fn execute(&mut self, spec: &CommandSpec, b: &Budget<'_>) -> Result<Reply> {
                if let Some(ProviderRequest::GithubArtifactZip { artifact_id, .. }) =
                    spec.provider_request()
                {
                    spec.authorize_provider_read()?;
                    return Ok(Reply {
                        exit_code: 0,
                        stdout: self.zips[artifact_id].clone(),
                    });
                }
                self.discovery.execute(spec, b)
            }
        }
        let mut zip_runner = MixedZipRunner {
            discovery: r,
            zips: std::collections::BTreeMap::from([(91, zip_a1), (92, zip_a2.clone())]),
        };
        let outcomes = inventory.download_artifacts_batch_for_attempts(
            &mut zip_runner,
            Path::new("."),
            &[("fmt-a1", 1), ("clippy-a2", 2)],
            &b,
        );
        let (sel1, _, _, files1) = outcomes[0].as_ref().unwrap().as_ref().unwrap();
        let (sel2, _, _, files2) = outcomes[1].as_ref().unwrap().as_ref().unwrap();
        assert_eq!(sel1.effective_job_run_attempt(), 1);
        assert_eq!(sel2.effective_job_run_attempt(), 2);
        assert!(files1.origin().ends_with("/runs/7/attempts/1/artifacts/91"));
        assert!(files2.origin().ends_with("/runs/7/attempts/2/artifacts/92"));

        // Tampered ZIP bytes for attempt-1 artifact MUST fail closed on SHA-256 verification.
        let mut bad_a1 = zip_runner.zips[&91].clone();
        bad_a1[0] ^= 0xff;
        zip_runner.zips.insert(91, bad_a1);
        let tampered = inventory.download_artifacts_batch_for_attempts(
            &mut zip_runner,
            Path::new("."),
            &[("fmt-a1", 1)],
            &b,
        );
        assert!(
            tampered[0].is_err(),
            "tampered attempt-1 artifact must be rejected"
        );

        // Adversarial mixed-attempt mutations: cross-SHA, cross-run, attempt 0, future attempt 3 -> ALL REJECTED.
        for case in ["cross_sha", "cross_run", "attempt_zero", "future_attempt"] {
            let mut adv = discovery_fixture();
            let run_path = adv
                .bodies
                .keys()
                .find(|p| p.contains("/workflows/99/runs?"))
                .unwrap()
                .clone();
            adv.bodies.get_mut(&run_path).unwrap()["workflow_runs"][0]["run_attempt"] = 2.into();
            adv.bodies.get_mut("repos/org/repo/actions/runs/7").unwrap()["run_attempt"] = 2.into();
            let (j_run_id, j_attempt, j_sha) = match case {
                "cross_sha" => (7u64, 1u32, "b".repeat(40)),
                "cross_run" => (8u64, 1u32, sha.clone()),
                "attempt_zero" => (7u64, 0u32, sha.clone()),
                _ => (7u64, 3u32, sha.clone()),
            };
            adv.bodies.insert(
                "repos/org/repo/actions/runs/7/attempts/2/jobs?per_page=100&page=1".into(),
                json!({
                    "total_count": 1,
                    "jobs": [{
                        "id": 10,
                        "run_id": j_run_id,
                        "run_attempt": j_attempt,
                        "head_sha": j_sha,
                        "name": "fmt",
                        "status": "completed",
                        "conclusion": "success",
                        "steps": [
                            {"name": "Run fmt", "number": 1, "status": "completed", "conclusion": "success"},
                            {"name": "Upload source custody", "number": 2, "status": "completed", "conclusion": "success"}
                        ]
                    }]
                }),
            );
            assert!(
                discover_workflow(&mut adv, &prepared(), ".github/workflows/ci.yml", &b).is_err(),
                "adversarial case {case} must fail closed"
            );
        }
    }
}
