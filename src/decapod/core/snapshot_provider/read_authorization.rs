//! Sealed read-only API argv validation. The official CLIs own their own HTTP
//! redirect behavior; this seal does not claim their redirects are host-pinned.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderReadKind {
    GithubObjects,
    GithubInstructionComment,
    GithubArtifactMetadata,
    GithubArtifactZip,
    GithubCommitChecks,
    GithubRuns,
    GithubJobs,
    GithubJobLog,
    BuildkiteBuilds,
    BuildkiteJobLog,
}
#[derive(Debug)]
pub struct AuthorizedProviderRead {
    kind: ProviderReadKind,
    url: String,
    scope: String,
}
impl AuthorizedProviderRead {
    pub fn kind(&self) -> ProviderReadKind {
        self.kind
    }
    pub fn method(&self) -> &'static str {
        "GET"
    }
    pub fn initial_url(&self) -> &str {
        &self.url
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    /// Callers must not silently grant a strict host-pinned HTTP policy to a CLI
    /// whose own redirect settings are not controllable by this bounded argv.
    pub fn official_cli_redirects_are_host_pinned(&self) -> bool {
        false
    }
}

/// Sealed write authorization for a single bounded GitHub Actions workflow rerun
/// triggered solely when a terminal attempt failed exclusively due to unacquired
/// hosted-runner capacity cancellations. Binds exact repository, workflow, run ID,
/// failed attempt, candidate HEAD, workspace branch ref, and accepted base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorizedGithubWorkflowRerun {
    root: PathBuf,
    repository: Repository,
    workflow_path: String,
    run_id: u64,
    failed_attempt: u32,
    rerun_failed_jobs: bool,
    source_head: String,
    source_ref: String,
    accepted_base: String,
    url: String,
    scope: String,
}
impl AuthorizedGithubWorkflowRerun {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        root: PathBuf,
        repository: Repository,
        workflow_path: String,
        run_id: u64,
        failed_attempt: u32,
        source_head: String,
        source_ref: String,
        accepted_base: String,
    ) -> Result<Self> {
        Self::build(
            root,
            repository,
            workflow_path,
            run_id,
            failed_attempt,
            false,
            source_head,
            source_ref,
            accepted_base,
        )
    }
    /// Authorize a failed-jobs-only rerun (`POST .../rerun-failed-jobs`) for the
    /// exact verified `(run_id, failed_attempt, source_head, source_ref, accepted_base)` (#2870).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_failed_jobs(
        root: PathBuf,
        repository: Repository,
        workflow_path: String,
        run_id: u64,
        failed_attempt: u32,
        source_head: String,
        source_ref: String,
        accepted_base: String,
    ) -> Result<Self> {
        Self::build(
            root,
            repository,
            workflow_path,
            run_id,
            failed_attempt,
            true,
            source_head,
            source_ref,
            accepted_base,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn build(
        root: PathBuf,
        repository: Repository,
        workflow_path: String,
        run_id: u64,
        failed_attempt: u32,
        rerun_failed_jobs: bool,
        source_head: String,
        source_ref: String,
        accepted_base: String,
    ) -> Result<Self> {
        github_artifacts::workflow_name(&workflow_path)?;
        ensure(
            run_id > 0 && failed_attempt > 0,
            "invalid GitHub workflow rerun run/attempt identity",
        )?;
        ensure(
            oid(&source_head) && oid(&accepted_base) && branch(&source_ref),
            "invalid GitHub workflow rerun candidate/base binding",
        )?;
        let suffix = if rerun_failed_jobs {
            "rerun-failed-jobs"
        } else {
            "rerun"
        };
        let path = format!("{}/actions/runs/{run_id}/{suffix}", repository.api());
        let url = format!("https://api.github.com/{path}");
        let scope = format!("github:{}", repository.full_name());
        Ok(Self {
            root,
            repository,
            workflow_path,
            run_id,
            failed_attempt,
            rerun_failed_jobs,
            source_head,
            source_ref,
            accepted_base,
            url,
            scope,
        })
    }
    pub fn rerun_failed_jobs(&self) -> bool {
        self.rerun_failed_jobs
    }
    pub fn method(&self) -> &'static str {
        "POST"
    }
    pub fn initial_url(&self) -> &str {
        &self.url
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    pub fn repository(&self) -> &Repository {
        &self.repository
    }
    pub fn workflow_path(&self) -> &str {
        &self.workflow_path
    }
    pub fn run_id(&self) -> u64 {
        self.run_id
    }
    pub fn failed_attempt(&self) -> u32 {
        self.failed_attempt
    }
    pub fn source_head(&self) -> &str {
        &self.source_head
    }
    pub fn source_ref(&self) -> &str {
        &self.source_ref
    }
    pub fn accepted_base(&self) -> &str {
        &self.accepted_base
    }
    pub(crate) fn api_path(&self) -> String {
        let suffix = if self.rerun_failed_jobs {
            "rerun-failed-jobs"
        } else {
            "rerun"
        };
        format!(
            "{}/actions/runs/{}/{suffix}",
            self.repository.api(),
            self.run_id
        )
    }
    pub(crate) fn command(self) -> CommandSpec {
        let path = self.api_path();
        let cwd = self.root.clone();
        CommandSpec {
            program: Program::Github,
            args: [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "POST",
                "--header",
                "Accept: application/vnd.github+json",
                &path,
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            cwd,
            organization: None,
            provider_request: Some(ProviderRequest::GithubRerunWorkflow(Box::new(self))),
        }
    }
}
fn number(s: &str, max: u64) -> bool {
    !s.starts_with('0')
        && s.bytes().all(|b| b.is_ascii_digit())
        && s.parse::<u64>().is_ok_and(|n| n > 0 && n <= max)
}
fn decode_segment(s: &str) -> Result<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let high = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| invalid("invalid API path encoding"))?;
            let low = bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or_else(|| invalid("invalid API path encoding"))?;
            out.push((high * 16 + low) as u8);
        } else {
            ensure(
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'),
                "unexpected API path character",
            )?;
            out.push(b);
        }
    }
    String::from_utf8(out).map_err(|_| invalid("non-UTF8 API path"))
}
fn source_branch(s: &str) -> bool {
    decode_segment(s).is_ok_and(|s| branch(&format!("refs/heads/{s}")))
}
fn query<'a>(s: &'a str, names: &[&str]) -> Result<Vec<&'a str>> {
    let parts: Vec<_> = s.split('&').collect();
    ensure(parts.len() == names.len(), "unexpected API query fields")?;
    parts
        .iter()
        .zip(names)
        .map(|(part, name)| {
            part.strip_prefix(&format!("{name}="))
                .ok_or_else(|| invalid("unexpected API query order/name"))
        })
        .collect()
}
impl CommandSpec {
    pub fn authorize_provider_read(&self) -> Result<AuthorizedProviderRead> {
        let (path, kind, scope, url) = match self.provider_request() {
            Some(ProviderRequest::GithubGet { path }) => {
                let p: Vec<_> = path.split('/').collect();
                ensure(
                    p.len() >= 5 && p[0] == "repos" && slug(p[1]) && slug(p[2]),
                    "invalid scoped GitHub API path",
                )?;
                let kind = match &p[3..] {
                    ["issues", "comments", id] if number(id, u64::MAX) => {
                        ProviderReadKind::GithubInstructionComment
                    }
                    ["actions", "artifacts", id] if number(id, u64::MAX) => {
                        ProviderReadKind::GithubArtifactMetadata
                    }
                    ["git", "commits", sha] if oid(sha) => ProviderReadKind::GithubObjects,
                    ["git", "ref", references @ ..]
                        if !references.is_empty()
                            && references
                                .iter()
                                .map(|s| decode_segment(s))
                                .collect::<Result<Vec<_>>>()
                                .is_ok_and(|r| branch(&format!("refs/{}", r.join("/")))) =>
                    {
                        ProviderReadKind::GithubObjects
                    }
                    ["commits", sha, endpoint] if oid(sha) => {
                        let (name, suffix) = endpoint
                            .split_once('?')
                            .ok_or_else(|| invalid("missing commit inventory pagination"))?;
                        let names = if name == "check-runs" {
                            vec!["filter", "per_page", "page"]
                        } else {
                            vec!["per_page", "page"]
                        };
                        ensure(
                            matches!(name, "statuses" | "check-runs"),
                            "unsupported commit inventory",
                        )?;
                        let q = query(suffix, &names)?;
                        let page = if name == "check-runs" {
                            ensure(q[0] == "all" && q[1] == "100", "unbounded checks inventory")?;
                            q[2]
                        } else {
                            ensure(q[0] == "100", "unbounded status inventory")?;
                            q[1]
                        };
                        ensure(number(page, 20), "unbounded commit inventory pages")?;
                        ProviderReadKind::GithubCommitChecks
                    }
                    ["actions", "runs", id] if number(id, u64::MAX) => ProviderReadKind::GithubRuns,
                    ["actions", "workflows", filename]
                        if filename.len() <= 200
                            && filename.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
                            })
                            && !filename.contains("..")
                            && (filename.ends_with(".yml") || filename.ends_with(".yaml")) =>
                    {
                        ProviderReadKind::GithubRuns
                    }
                    ["actions", "runs", run, artifacts] if number(run, u64::MAX) => {
                        let q = query(
                            artifacts
                                .strip_prefix("artifacts?")
                                .ok_or_else(|| invalid("invalid run artifact path"))?,
                            &["per_page", "page"],
                        )?;
                        ensure(
                            q[0] == "100" && number(q[1], 20),
                            "unbounded GitHub artifacts query",
                        )?;
                        ProviderReadKind::GithubArtifactMetadata
                    }
                    ["actions", "workflows", id, runs] if number(id, u64::MAX) => {
                        let q = query(
                            runs.strip_prefix("runs?")
                                .ok_or_else(|| invalid("invalid workflow runs path"))?,
                            &["head_sha", "event", "branch", "per_page", "page"],
                        )?;
                        ensure(
                            oid(q[0])
                                && q[1] == "push"
                                && source_branch(q[2])
                                && q[3] == "100"
                                && number(q[4], 10),
                            "unbounded/mismatched GitHub run query",
                        )?;
                        ProviderReadKind::GithubRuns
                    }
                    ["actions", "runs", run, "attempts", attempt, jobs]
                        if number(run, u64::MAX) && number(attempt, u32::MAX.into()) =>
                    {
                        let q = query(
                            jobs.strip_prefix("jobs?")
                                .ok_or_else(|| invalid("invalid attempt jobs path"))?,
                            &["per_page", "page"],
                        )?;
                        ensure(
                            q[0] == "100" && number(q[1], 20),
                            "unbounded GitHub jobs query",
                        )?;
                        ProviderReadKind::GithubJobs
                    }
                    _ => return Err(invalid("unsupported GitHub read endpoint")),
                };
                (
                    path.clone(),
                    kind,
                    format!("github:{}/{}", p[1], p[2]),
                    format!("https://api.github.com/{path}"),
                )
            }
            Some(ProviderRequest::GithubArtifactZip {
                repository,
                artifact_id,
                expected_bytes,
            }) => {
                ensure(
                    *artifact_id > 0 && *expected_bytes > 0 && *expected_bytes <= 256 * 1024 * 1024,
                    "invalid declared GitHub archive",
                )?;
                let path = format!("{}/actions/artifacts/{artifact_id}/zip", repository.api());
                (
                    path.clone(),
                    ProviderReadKind::GithubArtifactZip,
                    format!("github:{}", repository.full_name()),
                    format!("https://api.github.com/{path}"),
                )
            }
            Some(ProviderRequest::GithubJobLog { repository, job_id }) => {
                ensure(*job_id > 0, "invalid GitHub log job")?;
                let path = format!("{}/actions/jobs/{job_id}/logs", repository.api());
                (
                    path.clone(),
                    ProviderReadKind::GithubJobLog,
                    format!("github:{}", repository.full_name()),
                    format!("https://api.github.com/{path}"),
                )
            }
            Some(ProviderRequest::BuildkiteGet { organization, path }) => {
                ensure(
                    slug(organization) && self.organization.as_deref() == Some(organization),
                    "invalid Buildkite organization",
                )?;
                let p: Vec<_> = path.split('/').collect();
                ensure(
                    p.len() >= 4 && p[0].is_empty() && p[1] == "pipelines" && slug(p[2]),
                    "invalid scoped Buildkite path",
                )?;
                let kind = match &p[3..] {
                    [builds] if builds.starts_with("builds?") => {
                        let q = query(&builds[7..], &["commit", "branch", "per_page", "page"])?;
                        ensure(
                            oid(q[0]) && source_branch(q[1]) && q[2] == "100" && number(q[3], 10),
                            "unbounded/mismatched Buildkite build query",
                        )?;
                        ProviderReadKind::BuildkiteBuilds
                    }
                    ["builds", number_query] => {
                        let (n, q) = number_query
                            .split_once('?')
                            .ok_or_else(|| invalid("missing Buildkite retry policy"))?;
                        ensure(
                            number(n, u64::MAX) && q == "include_retried_jobs=false",
                            "unexpected Buildkite build policy",
                        )?;
                        ProviderReadKind::BuildkiteBuilds
                    }
                    ["builds", n, "jobs", id, "log"] if number(n, u64::MAX) && uuid(id) => {
                        ProviderReadKind::BuildkiteJobLog
                    }
                    _ => return Err(invalid("unsupported Buildkite read endpoint")),
                };
                (
                    path.clone(),
                    kind,
                    format!("buildkite:{organization}/{}", p[2]),
                    format!("https://api.buildkite.com/v2/organizations/{organization}{path}"),
                )
            }
            _ => return Err(invalid("request is not a sealed provider read")),
        };
        let expected: Vec<String> = match kind {
            ProviderReadKind::GithubObjects
            | ProviderReadKind::GithubInstructionComment
            | ProviderReadKind::GithubArtifactMetadata
            | ProviderReadKind::GithubArtifactZip
            | ProviderReadKind::GithubCommitChecks
            | ProviderReadKind::GithubRuns
            | ProviderReadKind::GithubJobs
            | ProviderReadKind::GithubJobLog => {
                ensure(
                    self.program == Program::Github && self.organization.is_none(),
                    "GitHub program mismatch",
                )?;
                [
                    "api",
                    "--hostname",
                    "github.com",
                    "--method",
                    "GET",
                    "--header",
                    "Accept: application/vnd.github+json",
                    &path,
                ]
                .into_iter()
                .map(str::to_owned)
                .collect()
            }
            ProviderReadKind::BuildkiteBuilds | ProviderReadKind::BuildkiteJobLog => {
                ensure(
                    self.program == Program::Buildkite,
                    "Buildkite program mismatch",
                )?;
                ["api", "--no-input", "--method", "GET", &path]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            }
        };
        ensure(
            self.args == expected,
            "provider argv differs from exact read contract",
        )?;
        Ok(AuthorizedProviderRead { kind, url, scope })
    }

    pub fn authorize_github_workflow_rerun(&self) -> Result<&AuthorizedGithubWorkflowRerun> {
        let Some(ProviderRequest::GithubRerunWorkflow(request)) = self.provider_request() else {
            return Err(invalid(
                "GitHub workflow rerun requires sealed capacity-retry authorization",
            ));
        };
        github_artifacts::workflow_name(&request.workflow_path)?;
        ensure(
            request.run_id > 0
                && request.failed_attempt > 0
                && oid(&request.source_head)
                && oid(&request.accepted_base)
                && branch(&request.source_ref),
            "invalid GitHub workflow rerun binding",
        )?;
        let path = request.api_path();
        ensure(
            request.url == format!("https://api.github.com/{path}")
                && request.scope == format!("github:{}", request.repository.full_name()),
            "GitHub workflow rerun URL or scope differs from repository binding",
        )?;
        ensure(
            self.program == Program::Github
                && self.organization.is_none()
                && self.cwd == request.root,
            "GitHub workflow rerun program or directory mismatch",
        )?;
        let expected: Vec<String> = [
            "api",
            "--hostname",
            "github.com",
            "--method",
            "POST",
            "--header",
            "Accept: application/vnd.github+json",
            &path,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        ensure(
            self.args == expected,
            "GitHub workflow rerun argv differs from exact sealed contract",
        )?;
        Ok(request)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn spec(path: &str) -> CommandSpec {
        CommandSpec {
            program: Program::Github,
            args: [
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "--header",
                "Accept: application/vnd.github+json",
                path,
            ]
            .map(str::to_owned)
            .to_vec(),
            cwd: "/tmp".into(),
            organization: None,
            provider_request: Some(ProviderRequest::GithubGet { path: path.into() }),
        }
    }
    #[test]
    fn nested_git_refs_are_scoped_and_traversal_is_rejected() {
        for path in [
            "repos/org/repo/git/ref/heads/master",
            "repos/org/repo/git/ref/heads/decapod/preflight/11111111-2222-3333-4444-555555555555",
            "repos/org/repo/git/ref/heads%2Fmaster",
        ] {
            assert_eq!(
                spec(path).authorize_provider_read().unwrap().kind(),
                ProviderReadKind::GithubObjects
            );
        }
        for path in [
            "repos/org/repo/git/ref/heads/../master",
            "repos/org/repo/git/ref/heads/%2e%2e/master",
            "repos/org/repo/git/ref/heads//master",
            "repos/org/repo/git/ref/heads/master?method=DELETE",
            "repos/org/repo/git/ref/heads/master.lock",
            "repos/org/repo/git/ref/heads/%00master",
            "repos/org/repo/git/ref/heads/master@%7B1%7D",
        ] {
            assert!(spec(path).authorize_provider_read().is_err(), "{path}");
        }
    }
    #[test]
    fn exact_gh_get_is_sealed_but_redirect_policy_not_invented() {
        let s = spec("repos/org/repo/actions/runs/17");
        let a = s.authorize_provider_read().unwrap();
        assert_eq!(a.method(), "GET");
        assert!(!a.official_cli_redirects_are_host_pinned());
        let source = spec("repos/org/repo/issues/comments/42");
        assert_eq!(
            source.authorize_provider_read().unwrap().kind(),
            ProviderReadKind::GithubInstructionComment
        );
        for endpoint in [
            "repos/org/repo/issues/comments/0",
            "repos/org/repo/issues/comments/42?method=PATCH",
            "repos/org/repo/issues/comments/42/delete",
        ] {
            assert!(spec(endpoint).authorize_provider_read().is_err());
        }
    }
    #[test]
    fn mismatched_argv_and_unbounded_queries_reject() {
        let mut s = spec("repos/org/repo/actions/runs/17");
        s.args[4] = "POST".into();
        assert!(s.authorize_provider_read().is_err());
        for p in [
            "https://evil.invalid/repos/org/repo/actions/runs/17",
            "repos/org/repo/actions/runs/17/cancel",
            "repos/org/repo/actions/runs/1/attempts/1/jobs?per_page=100&page=99",
        ] {
            assert!(spec(p).authorize_provider_read().is_err());
        }
    }
    #[test]
    fn original_workbranch_run_query_is_bounded_and_strict() {
        let sha = "a".repeat(40);
        for branch in ["work", "agent%2Fworker%2Ftask"] {
            let path = format!(
                "repos/org/repo/actions/workflows/17/runs?head_sha={sha}&event=push&branch={branch}&per_page=100&page=1"
            );
            assert!(spec(&path).authorize_provider_read().is_ok());
        }
        for branch in [
            "%2Fwork",
            "%2E%2E",
            "work%3Fbad",
            "work%00",
            "work.lock",
            "a%2F%2Fb",
        ] {
            let path = format!(
                "repos/org/repo/actions/workflows/17/runs?head_sha={sha}&event=push&branch={branch}&per_page=100&page=1"
            );
            assert!(spec(&path).authorize_provider_read().is_err(), "{branch}");
        }
    }
    #[test]
    fn sealed_github_workflow_rerun_allows_only_exact_bound_post() {
        let auth = AuthorizedGithubWorkflowRerun::new(
            "/tmp".into(),
            Repository::new("org", "repo").unwrap(),
            ".github/workflows/ci.yml".into(),
            42,
            1,
            "a".repeat(40),
            "refs/heads/work".into(),
            "b".repeat(40),
        )
        .unwrap();
        let mut cmd = auth.command();
        // Rerun write must never satisfy read authorization.
        assert!(cmd.authorize_provider_read().is_err());
        let verified = cmd.authorize_github_workflow_rerun().unwrap();
        assert_eq!(verified.method(), "POST");
        assert_eq!(
            verified.initial_url(),
            "https://api.github.com/repos/org/repo/actions/runs/42/rerun"
        );
        assert_eq!(verified.scope(), "github:org/repo");
        assert_eq!(verified.run_id(), 42);
        assert_eq!(verified.failed_attempt(), 1);

        // Tampering method, endpoint, extra args, or program must fail closed.
        let mut bad_method = AuthorizedGithubWorkflowRerun::new(
            "/tmp".into(),
            Repository::new("org", "repo").unwrap(),
            ".github/workflows/ci.yml".into(),
            42,
            1,
            "a".repeat(40),
            "refs/heads/work".into(),
            "b".repeat(40),
        )
        .unwrap()
        .command();
        bad_method.args[4] = "DELETE".into();
        assert!(bad_method.authorize_github_workflow_rerun().is_err());

        cmd.args[7] = "repos/org/repo/actions/runs/42/cancel".into();
        assert!(cmd.authorize_github_workflow_rerun().is_err());

        assert!(
            AuthorizedGithubWorkflowRerun::new(
                "/tmp".into(),
                Repository::new("org", "repo").unwrap(),
                ".github/workflows/ci.yml".into(),
                0,
                1,
                "a".repeat(40),
                "refs/heads/work".into(),
                "b".repeat(40),
            )
            .is_err()
        );

        // Failed-jobs-only rerun (#2870) binds exact `/rerun-failed-jobs` endpoint and rejects tampering.
        let failed_only = AuthorizedGithubWorkflowRerun::new_failed_jobs(
            "/tmp".into(),
            Repository::new("org", "repo").unwrap(),
            ".github/workflows/ci.yml".into(),
            42,
            1,
            "a".repeat(40),
            "refs/heads/work".into(),
            "b".repeat(40),
        )
        .unwrap();
        let mut failed_cmd = failed_only.command();
        assert!(failed_cmd.authorize_provider_read().is_err());
        let verified_failed = failed_cmd.authorize_github_workflow_rerun().unwrap();
        assert!(verified_failed.rerun_failed_jobs());
        assert_eq!(
            verified_failed.initial_url(),
            "https://api.github.com/repos/org/repo/actions/runs/42/rerun-failed-jobs"
        );
        failed_cmd.args[7] = "repos/org/repo/actions/runs/42/rerun".into();
        assert!(failed_cmd.authorize_github_workflow_rerun().is_err());
    }
}
