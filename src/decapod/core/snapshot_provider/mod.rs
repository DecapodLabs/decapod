//! Narrow snapshot transport and authenticated CI status collection.
//! No source-workflow interpreter, authorization policy, artifact attestor or
//! readiness verdict lives here. The independently reviewed plan is mandatory.
//! Results are fresh in-process observations; serialized imports cannot mint them.
pub mod artifact_archive;
pub mod automatic;
#[cfg(test)]
pub(crate) mod fixture_config;
pub mod github_artifacts;
mod github_quota;
pub mod provider;
pub mod public_buildkite;
pub mod read_authorization;
pub mod snapshot;
pub mod source_execution;
use super::readiness_evidence;

use super::bounded_process::{
    BoundedCommand, Cancellation, ProcessCapture, ProcessLimits, Termination,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub type Result<T> = io::Result<T>;
pub(crate) fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
pub(crate) fn ensure(ok: bool, message: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(invalid(message)) }
}
pub(crate) fn oid(v: &str) -> bool {
    matches!(v.len(), 40 | 64)
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && v.bytes().any(|b| b != b'0')
}
pub(crate) fn uuid(v: &str) -> bool {
    v.len() == 36
        && v.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
        && v.bytes().any(|b| matches!(b,b'1'..=b'9'|b'a'..=b'f'))
}
pub(crate) fn slug(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 100
        && v != "."
        && v != ".."
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !v.starts_with('-')
}
pub(crate) fn branch(v: &str) -> bool {
    v.starts_with("refs/heads/")
        && v.len() <= 512
        && !v.ends_with('.')
        && !v.contains("..")
        && !v.contains("@{")
        && v.bytes().all(|b| {
            b.is_ascii_graphic() && !matches!(b, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
        && v.split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock"))
}
pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
pub(crate) fn encode_path(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Repository {
    owner: String,
    name: String,
}
impl Repository {
    pub fn new(owner: &str, name: &str) -> Result<Self> {
        ensure(slug(owner) && slug(name), "invalid GitHub repository")?;
        Ok(Self {
            owner: owner.into(),
            name: name.into(),
        })
    }
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
    pub fn https_url(&self) -> String {
        format!("https://github.com/{}.git", self.full_name())
    }
    pub(crate) fn api(&self) -> String {
        format!("repos/{}", self.full_name())
    }
}

/// One deadline owns every subprocess and polling sleep. No background thread.
pub struct Budget<'a> {
    deadline: Instant,
    cancel: &'a Cancellation,
    pub(crate) max_bytes: usize,
    github_quota: std::sync::Arc<std::sync::Mutex<github_quota::GithubQuota>>,
}
impl<'a> Budget<'a> {
    pub fn new(timeout: Duration, max_bytes: usize, cancel: &'a Cancellation) -> Result<Self> {
        ensure(
            !timeout.is_zero()
                && timeout <= Duration::from_secs(7200)
                && max_bytes > 0
                && max_bytes <= 16 * 1024 * 1024,
            "invalid collection limits",
        )?;
        Ok(Self {
            deadline: Instant::now() + timeout,
            cancel,
            max_bytes,
            github_quota: Default::default(),
        })
    }
    pub(crate) fn remaining(&self) -> Result<Duration> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "CI operation cancelled",
            ));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "CI operation deadline exceeded")
            })
    }
    pub(crate) fn wait(&self, duration: Duration) -> Result<()> {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            let remaining = self.remaining()?;
            std::thread::sleep(
                Duration::from_millis(100)
                    .min(remaining)
                    .min(until.saturating_duration_since(Instant::now())),
            );
        }
        self.remaining()?;
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    GitLocal,
    GitTransport,
    Github,
    Buildkite,
}
/// Opaque to external callers. There is deliberately no arbitrary argv constructor.
#[derive(Debug)]
pub enum ProviderRequest {
    WorkspaceBranchPush(snapshot::AuthorizedWorkspaceBranchPush),
    GithubGet {
        path: String,
    },
    GithubArtifactZip {
        repository: Repository,
        artifact_id: u64,
        expected_bytes: usize,
    },
    GithubJobLog {
        repository: Repository,
        job_id: u64,
    },
    GithubRerunWorkflow(Box<read_authorization::AuthorizedGithubWorkflowRerun>),
    BuildkiteGet {
        organization: String,
        path: String,
    },
    BuildkiteCreate {
        organization: String,
        pipeline: String,
        request: Box<snapshot::SnapshotRequest>,
        transport_head: String,
    },
}

#[derive(Debug)]
pub struct CommandSpec {
    pub(crate) program: Program,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: PathBuf,
    pub(crate) organization: Option<String>,
    pub(crate) provider_request: Option<ProviderRequest>,
}
impl CommandSpec {
    pub fn provider_request(&self) -> Option<&ProviderRequest> {
        self.provider_request.as_ref()
    }
    pub fn program(&self) -> Program {
        self.program
    }
    pub fn arguments(&self) -> &[String] {
        &self.args
    }
}
#[derive(Debug)]
pub struct Reply {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
}
/// Test doubles implement this seam; runtime must use OfficialCli, never import JSON as custody.
pub trait Runner {
    fn execute(&mut self, command: &CommandSpec, budget: &Budget<'_>) -> Result<Reply>;

    /// Execute independent commands, preserving input order. Test doubles default
    /// to sequential execution; `OfficialCli` bounds parallel subprocesses.
    fn execute_batch(
        &mut self,
        commands: &[&CommandSpec],
        budget: &Budget<'_>,
    ) -> Vec<Result<Reply>> {
        commands
            .iter()
            .map(|spec| self.execute(spec, budget))
            .collect()
    }
}
/// Paths must identify already installed, trusted official binaries. No discovery,
/// installation, login, token extraction or persistent settings changes occur here.
type AuthorizationCheck = Box<dyn FnMut(&CommandSpec, &Path) -> Result<()>>;

const GITHUB_ETAG_CACHE_MAX_ENTRIES: usize = 128;
const GITHUB_ETAG_CACHE_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

pub struct OfficialCli {
    git: PathBuf,
    gh: Option<PathBuf>,
    bk: Option<PathBuf>,
    authorize: AuthorizationCheck,
    etag_cache: std::collections::BTreeMap<String, (String, Vec<u8>)>,
}
impl OfficialCli {
    /// Git-only transport paired with a sealed public reader or a trusted host.
    /// It cannot silently fall back to an authenticated provider CLI.
    pub fn git_only<A>(git: PathBuf, authorize: A) -> Result<Self>
    where
        A: FnMut(&CommandSpec, &Path) -> Result<()> + 'static,
    {
        ensure(
            git.is_absolute() && git.is_file(),
            "installed absolute Git required",
        )?;
        Ok(Self {
            git,
            gh: None,
            bk: None,
            authorize: Box::new(authorize),
            etag_cache: std::collections::BTreeMap::new(),
        })
    }
    pub fn new<A>(git: PathBuf, gh: PathBuf, bk: Option<PathBuf>, authorize: A) -> Result<Self>
    where
        A: FnMut(&CommandSpec, &Path) -> Result<()> + 'static,
    {
        for path in [&git, &gh].into_iter().chain(bk.as_ref()) {
            ensure(
                path.is_absolute() && path.is_file(),
                "official CLI must be an existing absolute executable path",
            )?;
        }
        Ok(Self {
            git,
            gh: Some(gh),
            bk,
            authorize: Box::new(authorize),
            etag_cache: std::collections::BTreeMap::new(),
        })
    }
}
impl OfficialCli {
    fn prepare_command(
        &mut self,
        spec: &CommandSpec,
        budget: &Budget<'_>,
    ) -> Result<(Command, ProcessLimits, bool)> {
        budget.remaining()?;
        let program = match spec.program {
            Program::GitLocal | Program::GitTransport => &self.git,
            Program::Github => self.gh.as_ref().ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "configured GitHub CLI unavailable")
            })?,
            Program::Buildkite => self.bk.as_ref().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "configured Buildkite CLI unavailable",
                )
            })?,
        };
        if matches!(
            spec.provider_request(),
            Some(
                ProviderRequest::GithubGet { .. }
                    | ProviderRequest::GithubArtifactZip { .. }
                    | ProviderRequest::GithubJobLog { .. }
                    | ProviderRequest::BuildkiteGet { .. }
            )
        ) {
            spec.authorize_provider_read()?;
        }
        if matches!(
            spec.provider_request(),
            Some(ProviderRequest::WorkspaceBranchPush(_))
        ) {
            spec.authorize_workspace_branch_push()?;
        }
        if matches!(
            spec.provider_request(),
            Some(ProviderRequest::GithubRerunWorkflow(_))
        ) {
            spec.authorize_github_workflow_rerun()?;
        }
        (self.authorize)(spec, program)?;
        let mut c = Command::new(program);
        c.current_dir(&spec.cwd);
        // Preserve already configured authentication under the official CLI. We
        // never inspect secret values. Disable output/debug/pager/browser hooks.
        c.env("GH_PROMPT_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env("PAGER", "cat")
            .env_remove("GH_DEBUG")
            .env_remove("DEBUG")
            .env_remove("GH_FORCE_TTY");
        if matches!(spec.program, Program::GitLocal | Program::GitTransport) {
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("GIT_") {
                    c.env_remove(key);
                }
            }
            c.env("GIT_ALLOW_PROTOCOL", "https")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_OPTIONAL_LOCKS", "0")
                .env("GIT_NO_LAZY_FETCH", "1");
            if spec.program == Program::GitLocal {
                c.env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null");
            }
            c.env("GIT_AUTHOR_NAME", "Decapod CI snapshot")
                .env("GIT_AUTHOR_EMAIL", "ci-snapshot@decapod.invalid")
                .env("GIT_COMMITTER_NAME", "Decapod CI snapshot")
                .env("GIT_COMMITTER_EMAIL", "ci-snapshot@decapod.invalid");
        }
        if let Some(org) = &spec.organization {
            c.env("BUILDKITE_ORGANIZATION_SLUG", org)
                .env("BUILDKITE_REST_API_ENDPOINT", "https://api.buildkite.com/")
                .env(
                    "BUILDKITE_GRAPHQL_ENDPOINT",
                    "https://graphql.buildkite.com/v1",
                )
                .env("BUILDKITE_NO_PAGER", "true")
                .env("BUILDKITE_NO_INPUT", "true")
                .env("BK_TELEMETRY", "false")
                .env_remove("BUILDKITE_DEBUG");
        }
        c.args(&spec.args);
        let (limits, is_artifact_zip) =
            if let Some(ProviderRequest::GithubArtifactZip { expected_bytes, .. }) =
                spec.provider_request()
            {
                (
                    ProcessLimits {
                        timeout: budget.remaining()?.min(Duration::from_secs(300)),
                        max_output_bytes: expected_bytes + 64 * 1024,
                    },
                    true,
                )
            } else {
                (
                    ProcessLimits {
                        timeout: budget.remaining()?.min(Duration::from_secs(30)),
                        max_output_bytes: budget.max_bytes,
                    },
                    false,
                )
            };
        Ok((c, limits, is_artifact_zip))
    }

    fn run_prepared_command(
        mut c: Command,
        limits: ProcessLimits,
        is_artifact_zip: bool,
        cancel: &Cancellation,
    ) -> Result<Reply> {
        let captured = if is_artifact_zip {
            // Metadata-verified declared body, separate from the JSON/log cap.
            c.bounded_artifact_capture(limits, cancel)?
        } else {
            c.bounded_capture(limits, cancel)?
        };
        Self::cli_reply(captured)
    }

    fn cli_reply(captured: ProcessCapture) -> Result<Reply> {
        match captured.termination {
            Termination::Exited => {}
            Termination::Cancelled => {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "official CLI cancelled",
                ));
            }
            Termination::TimedOut => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "official CLI timed out",
                ));
            }
            Termination::OutputLimit => return Err(invalid("official CLI output bound exceeded")),
        }
        Ok(Reply {
            exit_code: captured.output.status.code().unwrap_or(-1),
            stdout: captured.output.stdout,
        })
    }
    fn execute_github_get(
        &mut self,
        spec: &CommandSpec,
        path: &str,
        budget: &Budget<'_>,
    ) -> Result<Reply> {
        let read = spec.authorize_provider_read()?;
        let runs_metadata = read.kind() == read_authorization::ProviderReadKind::GithubRuns;
        let program = self.gh.as_ref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "configured GitHub CLI unavailable")
        })?;
        let mut c = Command::new(program);
        c.current_dir(&spec.cwd);
        c.env("GH_PROMPT_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env("PAGER", "cat")
            .env_remove("GH_DEBUG")
            .env_remove("DEBUG")
            .env_remove("GH_FORCE_TTY");
        let cached_etag = self.etag_cache.get(path).map(|(etag, _)| etag.clone());
        ensure(
            spec.args.first().map(String::as_str) == Some("api"),
            "unexpected official GitHub API argv",
        )?;
        c.arg("api").arg("-i");
        if let Some(etag) = &cached_etag {
            c.args(["--header", &format!("If-None-Match: {etag}")]);
        }
        c.args(&spec.args[1..]);
        let mut retried = false;
        let reply = loop {
            budget.wait_for_public_github_quota()?;
            (self.authorize)(spec, program)?;
            let limits = ProcessLimits {
                timeout: budget.remaining()?.min(Duration::from_secs(30)),
                max_output_bytes: budget.max_bytes,
            };
            let capture = c.bounded_capture(limits, budget.cancel)?;
            let Some(reason) = runs_metadata
                .then(|| github_metadata_retry_reason(&capture, read.initial_url()))
                .flatten()
            else {
                break Self::cli_reply(capture)?;
            };
            if let Ok((_, headers, _)) = parse_github_cli_http_response(&capture.output.stdout) {
                budget.observe_public_github_quota(headers)?;
            }
            if retried {
                return Err(io::Error::new(
                    reason,
                    format!(
                        "temporary GitHub metadata GET failed after retry: {}",
                        read.initial_url()
                    ),
                ));
            }
            budget.wait(Duration::from_millis(200))?;
            retried = true;
        };
        let Ok((status, header_bytes, body)) = parse_github_cli_http_response(&reply.stdout) else {
            return Ok(Reply {
                exit_code: if reply.exit_code == 0 {
                    1
                } else {
                    reply.exit_code
                },
                stdout: Vec::new(),
            });
        };
        if status == 304 {
            let (_, cached_body) = self.etag_cache.get(path).ok_or_else(|| {
                invalid(
                    "authenticated GitHub endpoint returned HTTP 304 without a matching in-process ETag",
                )
            })?;
            budget.observe_public_github_not_modified(header_bytes)?;
            return Ok(Reply {
                exit_code: 0,
                stdout: cached_body.clone(),
            });
        }
        budget.observe_public_github_quota(header_bytes)?;
        if reply.exit_code != 0 || status != 200 {
            return Ok(Reply {
                exit_code: if reply.exit_code == 0 {
                    1
                } else {
                    reply.exit_code
                },
                stdout: Vec::new(),
            });
        }
        if let Some(etag) = parse_valid_etag(header_bytes)
            && body.len() <= GITHUB_ETAG_CACHE_MAX_BODY_BYTES
        {
            if self.etag_cache.len() >= GITHUB_ETAG_CACHE_MAX_ENTRIES
                && !self.etag_cache.contains_key(path)
                && let Some(oldest) = self.etag_cache.keys().next().cloned()
            {
                self.etag_cache.remove(&oldest);
            }
            self.etag_cache
                .insert(path.to_string(), (etag, body.to_vec()));
        }
        Ok(Reply {
            exit_code: 0,
            stdout: body.to_vec(),
        })
    }

    fn execute_github_rerun(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
        spec.authorize_github_workflow_rerun()?;
        let program = self.gh.as_ref().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "configured GitHub CLI unavailable")
        })?;
        ensure(
            spec.args.first().map(String::as_str) == Some("api"),
            "unexpected official GitHub API argv",
        )?;
        budget.wait_for_public_github_quota()?;
        (self.authorize)(spec, program)?;
        let mut c = Command::new(program);
        c.current_dir(&spec.cwd);
        c.env("GH_PROMPT_DISABLED", "1")
            .env("GH_PAGER", "cat")
            .env("PAGER", "cat")
            .env_remove("GH_DEBUG")
            .env_remove("DEBUG")
            .env_remove("GH_FORCE_TTY");
        c.arg("api").arg("-i").args(&spec.args[1..]);
        let limits = ProcessLimits {
            timeout: budget.remaining()?.min(Duration::from_secs(30)),
            max_output_bytes: budget.max_bytes,
        };
        let capture = c.bounded_capture(limits, budget.cancel)?;
        let reply = Self::cli_reply(capture)?;
        let Ok((status, header_bytes, body)) = parse_github_cli_http_response(&reply.stdout) else {
            if reply.exit_code == 4 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "configured GitHub CLI authentication is required to rerun workflow",
                ));
            }
            return Ok(Reply {
                exit_code: if reply.exit_code == 0 {
                    1
                } else {
                    reply.exit_code
                },
                stdout: Vec::new(),
            });
        };
        budget.observe_public_github_quota(header_bytes)?;
        if matches!(status, 401 | 403) || reply.exit_code == 4 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "configured GitHub CLI is not authorized to rerun workflow",
            ));
        }
        if matches!(status, 408 | 500 | 502..=504) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                format!("GitHub workflow rerun failed with transient HTTP {status}"),
            ));
        }
        if !matches!(status, 200..=202) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("GitHub workflow rerun rejected with HTTP {status}"),
            ));
        }
        if reply.exit_code != 0 {
            return Ok(Reply {
                exit_code: reply.exit_code,
                stdout: Vec::new(),
            });
        }
        Ok(Reply {
            exit_code: 0,
            stdout: body.to_vec(),
        })
    }
}

fn github_metadata_retry_reason(capture: &ProcessCapture, endpoint: &str) -> Option<io::ErrorKind> {
    let http_status = parse_github_cli_http_response(&capture.output.stdout)
        .ok()
        .map(|(status, _, _)| status);
    match capture.termination {
        Termination::TimedOut => {
            return (!matches!(http_status, Some(400..=407 | 409..=499)))
                .then_some(io::ErrorKind::TimedOut);
        }
        Termination::Cancelled | Termination::OutputLimit => return None,
        Termination::Exited => {}
    }
    if let Some(status) = http_status {
        return matches!(status, 408 | 500 | 502..=504).then_some(io::ErrorKind::ConnectionAborted);
    }
    if capture.output.status.success() || !capture.output.stdout.is_empty() {
        return None;
    }
    // Inspect only a transport failure for this exact sealed GET. The raw
    // diagnostic may include network details and is never returned or logged.
    let error = std::str::from_utf8(&capture.output.stderr).ok()?;
    let prefix = format!("Get \"{endpoint}\": ");
    let reason = error.trim().strip_prefix(&prefix)?;
    match reason {
        "net/http: TLS handshake timeout" | "context deadline exceeded" => {
            Some(io::ErrorKind::TimedOut)
        }
        "EOF" | "unexpected EOF" => Some(io::ErrorKind::UnexpectedEof),
        reason
            if reason.starts_with("read tcp ")
                && reason.ends_with(": connection reset by peer") =>
        {
            Some(io::ErrorKind::ConnectionReset)
        }
        _ => None,
    }
}
impl Runner for OfficialCli {
    fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
        if spec.program == Program::Github
            && let Some(ProviderRequest::GithubGet { path }) = spec.provider_request()
        {
            return self.execute_github_get(spec, path, budget);
        }
        if spec.program == Program::Github
            && matches!(
                spec.provider_request(),
                Some(ProviderRequest::GithubRerunWorkflow(_))
            )
        {
            return self.execute_github_rerun(spec, budget);
        }
        let (cmd, limits, is_artifact_zip) = self.prepare_command(spec, budget)?;
        Self::run_prepared_command(cmd, limits, is_artifact_zip, budget.cancel)
    }

    fn execute_batch(
        &mut self,
        commands: &[&CommandSpec],
        budget: &Budget<'_>,
    ) -> Vec<Result<Reply>> {
        const MAX_CONCURRENT_SUBPROCESSES: usize = 6;
        if commands.len() <= 1 {
            return commands
                .iter()
                .map(|spec| self.execute(spec, budget))
                .collect();
        }
        struct BatchTask {
            out_idx: usize,
            cmd: Command,
            limits: ProcessLimits,
            is_zip: bool,
        }
        let prepared: Vec<Result<(Command, ProcessLimits, bool)>> = commands
            .iter()
            .map(|spec| self.prepare_command(spec, budget))
            .collect();
        let mut results: Vec<Option<Result<Reply>>> = (0..prepared.len()).map(|_| None).collect();
        let mut tasks: Vec<BatchTask> = Vec::new();
        for (idx, item) in prepared.into_iter().enumerate() {
            match item {
                Ok((cmd, limits, is_zip)) => tasks.push(BatchTask {
                    out_idx: idx,
                    cmd,
                    limits,
                    is_zip,
                }),
                Err(err) => results[idx] = Some(Err(err)),
            }
        }
        if !tasks.is_empty() {
            let workers = MAX_CONCURRENT_SUBPROCESSES.min(tasks.len());
            let cursor = std::sync::atomic::AtomicUsize::new(0);
            let slots: Vec<std::sync::Mutex<Option<BatchTask>>> = tasks
                .into_iter()
                .map(|item| std::sync::Mutex::new(Some(item)))
                .collect();
            let outputs: Vec<std::sync::Mutex<Option<Result<Reply>>>> = (0..results.len())
                .map(|_| std::sync::Mutex::new(None))
                .collect();
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        loop {
                            let task_idx =
                                cursor.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if task_idx >= slots.len() {
                                break;
                            }
                            let Some(BatchTask {
                                out_idx,
                                cmd,
                                limits,
                                is_zip,
                            }) = slots[task_idx].lock().unwrap().take()
                            else {
                                continue;
                            };
                            let outcome = match budget.remaining() {
                                Ok(_) => {
                                    Self::run_prepared_command(cmd, limits, is_zip, budget.cancel)
                                }
                                Err(err) => Err(err),
                            };
                            *outputs[out_idx].lock().unwrap() = Some(outcome);
                        }
                    });
                }
            });
            for (idx, slot) in outputs.into_iter().enumerate() {
                if let Some(outcome) = slot.into_inner().unwrap() {
                    results[idx] = Some(outcome);
                }
            }
        }
        results
            .into_iter()
            .map(|item| {
                item.unwrap_or_else(|| Err(io::Error::other("missing batch execution outcome")))
            })
            .collect()
    }
}
pub(crate) fn captured(
    runner: &mut impl Runner,
    spec: &CommandSpec,
    budget: &Budget<'_>,
) -> Result<Reply> {
    budget.remaining()?;
    let result = runner.execute(spec, budget)?;
    ensure(
        result.stdout.len() <= budget.max_bytes,
        "provider output exceeded bound",
    )?;
    Ok(result)
}
pub(crate) fn checked(
    runner: &mut impl Runner,
    spec: CommandSpec,
    budget: &Budget<'_>,
) -> Result<Vec<u8>> {
    budget.remaining()?;
    let r = captured(runner, &spec, budget)?;
    ensure(
        r.stdout.len() <= budget.max_bytes,
        "provider output exceeded bound",
    )?;
    if r.exit_code != 0 {
        // Only the typed read seal can supply an endpoint. Never echo raw argv,
        // stdout, stderr, environment, unvalidated URLs or signed query values.
        let operation = match spec.authorize_provider_read() {
            Ok(read) => format!(
                "operation={:?} method={} endpoint={}",
                read.kind(),
                read.method(),
                read.initial_url()
            ),
            Err(_) => format!("operation={:?}", spec.program()),
        };
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "official CLI request failed: {operation} exit_code={}; authentication or provider availability must be resolved without extracting tokens",
                r.exit_code
            ),
        ));
    }
    Ok(r.stdout)
}
pub(crate) fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| invalid("non-UTF8 provider response"))
}
pub(crate) fn git_spec(root: &Path, args: &[&str], transport: bool) -> CommandSpec {
    let mut a = vec![
        "--no-replace-objects",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.untrackedCache=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "commit.gpgSign=false",
        "-c",
        "push.followTags=false",
        "-c",
        "push.recurseSubmodules=no",
        "-c",
        "http.sslVerify=true",
        "-c",
        "http.followRedirects=false",
    ]
    .into_iter()
    .map(str::to_string)
    .collect::<Vec<_>>();
    a.extend(args.iter().map(|v| v.to_string()));
    CommandSpec {
        program: if transport {
            Program::GitTransport
        } else {
            Program::GitLocal
        },
        args: a,
        cwd: root.into(),
        organization: None,
        provider_request: None,
    }
}

/// Keep only the host's existing network route, opaquely. No values are logged,
/// persisted, interpreted as service credentials, or transferred to API headers.
/// Removing this route could bypass configured network policy or break DNS.
pub(crate) fn public_network_environment(command: &mut Command) {
    command.env_clear();
    for name in [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
        "no_proxy",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

/// Explicit public-read mode, chosen before making requests. It is not an auth
/// error fallback and never accesses private data or Buildkite APIs anonymously.
/// TLS authenticates api.github.com; no account credential is sent. Curl must
/// already be installed/trusted. User curl config, environment, cookies, netrc,
/// external auth helpers are unavailable to this narrow client. Only the exact
/// job-log endpoint may follow up to three provider-issued HTTPS redirects.
/// Bounded in-process ETag validator cache (#1573). Never persisted across runs;
/// every poll still performs a live TLS conditional GET (`If-None-Match`) against
/// `api.github.com` and fails closed on unexpected 304 or invalid ETag syntax.
const PUBLIC_GITHUB_ETAG_CACHE_MAX_ENTRIES: usize = 64;
const PUBLIC_GITHUB_ETAG_CACHE_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

fn parse_github_cli_http_response(bytes: &[u8]) -> Result<(u16, &[u8], &[u8])> {
    let (end, sep_len) = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| (pos, 4))
        .or_else(|| {
            bytes
                .windows(2)
                .position(|w| w == b"\n\n")
                .map(|pos| (pos, 2))
        })
        .ok_or_else(|| invalid("official GitHub CLI response lacks HTTP headers"))?;
    ensure(end <= 64 * 1024, "provider HTTP headers exceed bound")?;
    let headers =
        std::str::from_utf8(&bytes[..end]).map_err(|_| invalid("invalid provider HTTP headers"))?;
    let mut lines = headers.split('\n').map(|line| line.trim_end_matches('\r'));
    let status_line = lines
        .next()
        .ok_or_else(|| invalid("missing provider HTTP status"))?;
    let mut status_parts = status_line.split_whitespace();
    ensure(
        matches!(
            status_parts.next(),
            Some("HTTP/1.0" | "HTTP/1.1" | "HTTP/2" | "HTTP/2.0" | "HTTP/3")
        ),
        "unsupported provider HTTP protocol",
    )?;
    let status = status_parts
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| invalid("invalid provider HTTP status"))?;
    Ok((status, &bytes[..end + sep_len], &bytes[end + sep_len..]))
}

fn parse_valid_etag(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .or_else(|| bytes.windows(2).position(|w| w == b"\n\n"))?;
    if end > 64 * 1024 {
        return None;
    }
    let headers = std::str::from_utf8(&bytes[..end]).ok()?;
    let mut values = headers
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .skip(1)
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("etag").then_some(value.trim())
        });
    let value = values.next()?;
    if values.next().is_some()
        || value.len() < 2
        || value.len() > 256
        || !value.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return None;
    }
    Some(value.to_string())
}

pub struct PublicGithubReads<R> {
    curl: PathBuf,
    repository: Repository,
    other: R,
    authorize: AuthorizationCheck,
    etag_cache: std::collections::BTreeMap<String, (String, Vec<u8>)>,
}
impl<R: Runner> PublicGithubReads<R> {
    pub fn new<A>(curl: PathBuf, repository: Repository, other: R, authorize: A) -> Result<Self>
    where
        A: FnMut(&CommandSpec, &Path) -> Result<()> + 'static,
    {
        ensure(
            curl.is_absolute() && curl.is_file(),
            "public API reader requires installed absolute curl path",
        )?;
        Ok(Self {
            curl,
            repository,
            other,
            authorize: Box::new(authorize),
            etag_cache: std::collections::BTreeMap::new(),
        })
    }
}
impl<R: Runner> Runner for PublicGithubReads<R> {
    fn execute(&mut self, spec: &CommandSpec, budget: &Budget<'_>) -> Result<Reply> {
        let (path, logs) = match spec.provider_request() {
            Some(ProviderRequest::GithubGet { path }) => (path.clone(), false),
            Some(ProviderRequest::GithubJobLog { repository, job_id }) => {
                ensure(
                    repository == &self.repository && *job_id > 0,
                    "public log repository mismatch",
                )?;
                (
                    format!("{}/actions/jobs/{job_id}/logs", repository.api()),
                    true,
                )
            }
            _ => return self.other.execute(spec, budget),
        };
        spec.authorize_provider_read()?;
        // An observed, host-pinned GitHub log-storage route is not yet available.
        // Never follow arbitrary HTTPS redirects under a strict public read grant.
        ensure(
            !logs,
            "public GitHub job-log storage redirect is unsupported; use an authorized configured official CLI or supported host integration",
        )?;
        ensure(
            path.starts_with(&format!("{}/", self.repository.api())),
            "public reader repository mismatch",
        )?;
        budget.wait_for_public_github_quota()?;
        (self.authorize)(spec, &self.curl)?;
        let mut command = Command::new(&self.curl);
        public_network_environment(&mut command);
        command.current_dir(&spec.cwd).args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--connect-timeout",
            "10",
            "--request",
            "GET",
            "--header",
            "Accept: application/vnd.github+json",
        ]);
        let cached_etag = self.etag_cache.get(&path).map(|(etag, _)| etag.clone());
        if let Some(etag) = &cached_etag {
            command.args(["--header", &format!("If-None-Match: {etag}")]);
        }
        command.args([
            "--max-redirs",
            "0",
            "--dump-header",
            "-",
            "--suppress-connect-headers",
        ]);
        command.args(["--url", &format!("https://api.github.com/{path}")]);
        let output = command.bounded_capture(
            ProcessLimits {
                timeout: budget.remaining()?.min(Duration::from_secs(30)),
                max_output_bytes: budget.max_bytes,
            },
            budget.cancel,
        )?;
        match output.termination {
            Termination::Exited => {
                let read = spec.authorize_provider_read()?;
                if !output.output.status.success() {
                    return Err(public_http_failure(
                        &format!("{:?}", read.kind()),
                        read.initial_url(),
                        output.output.status.code().unwrap_or(-1),
                        &output.output.stdout,
                    ));
                }
                let (status, _, body) = public_buildkite::http_response(&output.output.stdout)?;
                if status == 304 {
                    let (_, cached_body) = self.etag_cache.get(&path).ok_or_else(|| {
                        invalid(
                            "public GitHub endpoint returned HTTP 304 without a matching in-process ETag",
                        )
                    })?;
                    budget.observe_public_github_not_modified(&output.output.stdout)?;
                    return Ok(Reply {
                        exit_code: 0,
                        stdout: cached_body.clone(),
                    });
                }
                ensure(
                    status == 200,
                    "public GitHub endpoint did not return HTTP 200",
                )?;
                budget.observe_public_github_quota(&output.output.stdout)?;
                if let Some(etag) = parse_valid_etag(&output.output.stdout)
                    && body.len() <= PUBLIC_GITHUB_ETAG_CACHE_MAX_BODY_BYTES
                {
                    if self.etag_cache.len() >= PUBLIC_GITHUB_ETAG_CACHE_MAX_ENTRIES
                        && !self.etag_cache.contains_key(&path)
                        && let Some(oldest) = self.etag_cache.keys().next().cloned()
                    {
                        self.etag_cache.remove(&oldest);
                    }
                    self.etag_cache.insert(path, (etag, body.to_vec()));
                }
                Ok(Reply {
                    exit_code: 0,
                    stdout: body.to_vec(),
                })
            }
            Termination::Cancelled => Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "public API read cancelled",
            )),
            Termination::TimedOut => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "public API read timed out",
            )),
            Termination::OutputLimit => Err(invalid("public API read exceeded output bound")),
        }
    }
}

/// Error-only diagnostics from the original bounded response. Endpoint must come
/// from the typed seal, never a redirect Location or curl stderr. GitHub's quota
/// headers use decimal seconds/epoch; unsupported or duplicate values are omitted.
fn public_http_failure(operation: &str, endpoint: &str, exit_code: i32, bytes: &[u8]) -> io::Error {
    public_http_failure_after_attempts(operation, endpoint, exit_code, bytes, 1)
}
fn public_http_failure_after_attempts(
    operation: &str,
    endpoint: &str,
    exit_code: i32,
    bytes: &[u8],
    attempts: u8,
) -> io::Error {
    let status = public_buildkite::http_response(bytes)
        .ok()
        .map(|(status, _, _)| status);
    let mut hints = std::collections::BTreeMap::<&str, Option<u64>>::new();
    if let Some(end) = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .filter(|end| *end <= 64 * 1024)
        && let Ok(headers) = std::str::from_utf8(&bytes[..end])
    {
        for line in headers.split("\r\n").skip(1) {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let key = if name.eq_ignore_ascii_case("retry-after") {
                "retry_after_seconds"
            } else if name.eq_ignore_ascii_case("x-ratelimit-reset") {
                "rate_limit_reset_unix"
            } else {
                continue;
            };
            let value = value.trim();
            let number = (!value.is_empty()
                && value.len() <= 20
                && value.bytes().all(|b| b.is_ascii_digit()))
            .then(|| value.parse::<u64>().ok())
            .flatten();
            hints
                .entry(key)
                .and_modify(|value| *value = None)
                .or_insert(number);
        }
    }
    let mut detail = format!(
        "public provider request failed: operation={operation} method=GET endpoint={endpoint} exit_code={exit_code} http_status={}",
        status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "unavailable".into())
    );
    for (name, value) in hints {
        if let Some(value) = value {
            detail.push_str(&format!(" {name}={value}"));
        }
    }
    if attempts == 1 {
        detail.push_str("; no automatic retry or alternate authentication route was attempted");
    } else {
        detail.push_str(&format!(
            "; bounded_timeout_attempts={attempts}; no alternate authentication route was attempted"
        ));
    }
    io::Error::other(detail)
}

#[cfg(all(test, unix))]
fn write_curl_fixture(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    // Write in a child so a parallel fork of the test process cannot retain
    // the write descriptor and prevent Linux from executing the fixture.
    let written = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '%s' \"$1\" > \"$2\"",
            "write-executable-fixture",
        ])
        .arg(script)
        .arg(path)
        .output()
        .expect("write synthetic executable in child process");
    assert!(
        written.status.success(),
        "write executable fixture {}: {}",
        path.display(),
        String::from_utf8_lossy(&written.stderr)
    );
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(test)]
mod request_failure_tests {
    #[cfg(unix)]
    use super::write_curl_fixture as write_executable_fixture;
    use super::*;
    struct Failed(usize);
    impl Runner for Failed {
        fn execute(&mut self, _: &CommandSpec, _: &Budget<'_>) -> Result<Reply> {
            self.0 += 1;
            Ok(Reply {
                exit_code: 22,
                stdout: b"untrusted-response-private-value".to_vec(),
            })
        }
    }
    #[test]
    fn failed_request_identifies_only_sealed_public_endpoint_and_exit() {
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(2), 4096, &cancel).unwrap();
        let path = format!(
            "repos/org/repo/commits/{}/check-runs?filter=all&per_page=100&page=1",
            "a".repeat(40)
        );
        let mut runner = Failed(0);
        let error = checked(
            &mut runner,
            provider::gh_spec(Path::new("/tmp"), &path),
            &budget,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let message = error.to_string();
        assert!(message.contains("operation=GithubCommitChecks method=GET"));
        assert!(message.contains(&format!("endpoint=https://api.github.com/{path}")));
        assert!(message.contains("exit_code=22"));
        assert!(!message.contains("untrusted-response-private-value"));
        assert_eq!(runner.0, 1);
    }
    #[test]
    fn unsealed_url_or_local_argv_never_enters_failure_diagnostic() {
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(2), 4096, &cancel).unwrap();
        for spec in [
            provider::gh_spec(
                Path::new("/tmp"),
                "https://user:private-value@evil.invalid/private-path?token=private-value",
            ),
            git_spec(Path::new("/tmp"), &["show", "private-value"], false),
        ] {
            let mut runner = Failed(0);
            let message = checked(&mut runner, spec, &budget).unwrap_err().to_string();
            assert!(message.contains("exit_code=22"));
            for hidden in [
                "private-value",
                "evil.invalid",
                "private-path",
                "untrusted-response",
                "endpoint=",
            ] {
                assert!(!message.contains(hidden));
            }
            assert_eq!(runner.0, 1);
        }
    }
    #[test]
    fn public_http_quota_failure_preserves_only_status_and_numeric_retry_hints() {
        let bytes = b"HTTP/2 403 Forbidden\r\nRetry-After: 60\r\nX-RateLimit-Reset: 1791787200\r\nSet-Cookie: private-cookie\r\nLocation: https://evil.invalid/?signature=private-value\r\nX-Other: private-header\r\n\r\nprivate-body";
        let error = public_http_failure(
            "GithubCommitChecks",
            "https://api.github.com/repos/org/repo/commits/exact/check-runs",
            22,
            bytes,
        )
        .to_string();
        for wanted in [
            "http_status=403",
            "exit_code=22",
            "retry_after_seconds=60",
            "rate_limit_reset_unix=1791787200",
        ] {
            assert!(error.contains(wanted));
        }
        for hidden in [
            "private",
            "evil.invalid",
            "signature",
            "Set-Cookie",
            "Forbidden",
        ] {
            assert!(!error.contains(hidden));
        }
    }
    #[test]
    fn malformed_duplicate_or_absent_rate_headers_never_escape() {
        for bytes in [
            b"HTTP/1.1 429 Rate Limited\r\nRetry-After: private-value\r\nX-RateLimit-Reset: 18446744073709551616\r\n\r\n".as_slice(),
            b"HTTP/1.1 429 Rate Limited\r\nRetry-After: 60\r\nRetry-After: 90\r\n\r\n".as_slice(),
        ] {
            let error = public_http_failure("GithubCommitChecks", "https://api.github.com/repos/org/repo/commits/exact/check-runs", 22, bytes).to_string();
            assert!(error.contains("http_status=429"));
            assert!(!error.contains("private-value"));
            assert!(!error.contains("retry_after_seconds="));
            assert!(!error.contains("rate_limit_reset_unix="));
        }
        let error = public_http_failure(
            "GithubCommitChecks",
            "https://api.github.com/repos/org/repo/commits/exact/check-runs",
            6,
            b"private transport output",
        )
        .to_string();
        assert!(error.contains("http_status=unavailable"));
        assert!(!error.contains("private transport output"));
    }
    #[cfg(unix)]
    #[test]
    fn public_curl_adapter_strips_success_headers_and_reports_quota_without_body_or_stderr() {
        let temp = tempfile::tempdir().unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(3), 65536, &cancel).unwrap();
        for failed in [false, true] {
            let status = if failed {
                "429 Too Many Requests"
            } else {
                "200 OK"
            };
            let exit = if failed { 22 } else { 0 };
            let curl = temp.path().join(if failed {
                "synthetic-curl-rate-limited"
            } else {
                "synthetic-curl-success"
            });
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in *'--dump-header - --suppress-connect-headers'*) ;; *) exit 99;; esac\nprintf 'HTTP/2 {status}\\r\\nRetry-After: 60\\r\\nX-RateLimit-Reset: 1791787200\\r\\nSet-Cookie: private-cookie\\r\\n\\r\\n{{}}'\nprintf 'private-stderr' >&2\nexit {exit}\n"
            );
            write_executable_fixture(&curl, &script);
            let mut runner = PublicGithubReads::new(
                curl,
                Repository::new("org", "repo").unwrap(),
                Failed(0),
                |spec, _| {
                    spec.authorize_provider_read()?;
                    Ok(())
                },
            )
            .unwrap();
            let result = runner.execute(
                &provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7"),
                &budget,
            );
            if failed {
                let message = result.unwrap_err().to_string();
                assert!(message.contains("http_status=429"), "{message}");
                assert!(message.contains("retry_after_seconds=60"));
                assert!(message.contains("rate_limit_reset_unix=1791787200"));
                assert!(!message.contains("private"));
                assert!(!message.contains("{}"));
            } else {
                let reply = result.unwrap();
                assert_eq!(reply.exit_code, 0);
                assert_eq!(reply.stdout, b"{}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn official_cli_execute_batch_runs_concurrently_preserving_order_and_failures() {
        let temp = tempfile::tempdir().unwrap();
        let git = temp.path().join("fake-git");
        let gh = temp.path().join("fake-gh");
        write_executable_fixture(&git, "#!/bin/sh\nexit 0\n");
        write_executable_fixture(
            &gh,
            "#!/bin/sh\nsleep 0.05\ncase \"$*\" in *'/artifacts/2/'*) echo fail >&2; exit 22;; esac\nprintf 'ok-%s' \"$*\"\n",
        );
        let mut runner = OfficialCli::new(git, gh, None, |spec, _| {
            spec.authorize_provider_read()?;
            Ok(())
        })
        .unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(5), 65536, &cancel).unwrap();
        let specs: Vec<CommandSpec> = (1u64..=6)
            .map(|id| {
                let mut spec = provider::gh_spec(
                    temp.path(),
                    &format!("repos/org/repo/actions/artifacts/{id}/zip"),
                );
                spec.provider_request = Some(ProviderRequest::GithubArtifactZip {
                    repository: Repository::new("org", "repo").unwrap(),
                    artifact_id: id,
                    expected_bytes: 1024,
                });
                spec
            })
            .collect();
        let refs: Vec<&CommandSpec> = specs.iter().collect();
        let results = runner.execute_batch(&refs, &budget);
        assert_eq!(results.len(), 6);
        for (idx, res) in results.into_iter().enumerate() {
            let reply = res.unwrap();
            let id = idx + 1;
            if id == 2 {
                assert_eq!(reply.exit_code, 22);
            } else {
                assert_eq!(reply.exit_code, 0);
                let text = String::from_utf8(reply.stdout).unwrap();
                assert!(text.contains(&format!("artifacts/{id}/zip")), "{text}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn official_cli_github_get_uses_etag_304_cache_and_quota_observation() {
        let temp = tempfile::tempdir().unwrap();
        let git = temp.path().join("fake-git");
        let gh = temp.path().join("fake-gh");
        let state = temp.path().join("calls");
        write_executable_fixture(&git, "#!/bin/sh\nexit 0\n");
        write_executable_fixture(
            &gh,
            &format!(
                "#!/bin/sh\n\
                case \"$*\" in *'api -i '*) ;; *) exit 98;; esac\n\
                n=$(($(cat \"{}\" 2>/dev/null || echo 0) + 1))\n\
                echo \"$n\" > \"{}\"\n\
                if [ \"$n\" = 1 ]; then\n\
                  printf 'HTTP/2.0 200 OK\\nETag: W/\"run-1\"\\r\\nX-RateLimit-Remaining: 4990\\r\\nX-RateLimit-Reset: 1899999999\\r\\n\\r\\n{{\"id\":7}}'\n\
                  exit 0\n\
                fi\n\
                case \"$*\" in *'If-None-Match: W/\"run-1\"'*) ;; *) exit 97;; esac\n\
                printf 'HTTP/2.0 304 Not Modified\\nETag: W/\"run-1\"\\r\\nX-RateLimit-Remaining: 4990\\r\\nX-RateLimit-Reset: 1899999999\\r\\n\\r\\n'\n\
                echo 'gh: HTTP 304' >&2\n\
                exit 1\n",
                state.display(),
                state.display()
            ),
        );
        let mut runner = OfficialCli::new(git, gh, None, |spec, _| {
            spec.authorize_provider_read()?;
            Ok(())
        })
        .unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(5), 65536, &cancel).unwrap();
        let spec = provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7");

        let r1 = checked(&mut runner, spec, &budget).unwrap();
        assert_eq!(r1, br#"{"id":7}"#);
        assert_eq!(budget.public_github_requests().unwrap(), 1);

        // Second poll sends If-None-Match; fake-gh exits 1 with HTTP/2.0 304 Not Modified.
        let r2 = checked(
            &mut runner,
            provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7"),
            &budget,
        )
        .unwrap();
        assert_eq!(r2, br#"{"id":7}"#);
        assert_eq!(budget.public_github_requests().unwrap(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn github_run_metadata_retry_reauthorizes_and_preserves_denial() {
        use std::cell::Cell;
        use std::rc::Rc;

        let path = "repos/org/repo/actions/runs/7";
        let transient_headers = "printf 'HTTP/2 503 Service Unavailable\\r\\n\\r\\nprivate-body'";
        let transient_transport = "printf '%s\\n' 'Get \"https://api.github.com/repos/org/repo/actions/runs/7\": EOF' >&2";
        let denial = "printf 'HTTP/2 403 Forbidden\\r\\n\\r\\nprivate-body'";
        let missing_auth = "printf '%s\\n' 'gh: configure your authentication' >&2";
        for (first, authorize_again, expected_attempts) in [
            (transient_headers, true, 2),
            (transient_transport, true, 2),
            (denial, true, 1),
            (missing_auth, true, 1),
            (transient_headers, false, 2),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let executable = temp.path().join("fake-gh");
            let script = format!(
                "#!/bin/sh\ncase \"$*\" in *'{path}'*) ;; *) exit 99;; esac\nif test ! -f attempted; then\n  : > attempted\n  {first}\n  exit 1\nfi\n: > repeated\nprintf 'HTTP/2 200 OK\\r\\n\\r\\n{{\"id\":7}}'\n"
            );
            write_executable_fixture(&executable, &script);
            let attempts = Rc::new(Cell::new(0));
            let seen = Rc::clone(&attempts);
            let mut runner =
                OfficialCli::new(executable.clone(), executable, None, move |spec, _| {
                    let read = spec.authorize_provider_read()?;
                    assert_eq!(read.initial_url(), format!("https://api.github.com/{path}"));
                    seen.set(seen.get() + 1);
                    if !authorize_again && seen.get() == 2 {
                        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
                    }
                    Ok(())
                })
                .unwrap();
            let cancel = Cancellation::default();
            let budget = Budget::new(Duration::from_secs(3), 65536, &cancel).unwrap();
            let result = checked(&mut runner, provider::gh_spec(temp.path(), path), &budget);
            assert_eq!(attempts.get(), expected_attempts);
            let should_repeat = authorize_again && expected_attempts == 2;
            assert_eq!(temp.path().join("repeated").exists(), should_repeat);
            if should_repeat {
                assert_eq!(result.unwrap(), br#"{"id":7}"#);
            } else {
                let error = result.unwrap_err();
                assert!(!error.to_string().contains("private-body"));
                if !authorize_again {
                    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn github_run_metadata_retry_stops_at_known_denial_even_if_process_times_out() {
        use std::os::unix::process::ExitStatusExt;

        let mut capture = ProcessCapture {
            output: std::process::Output {
                status: std::process::ExitStatus::from_raw(256),
                stdout: b"HTTP/2 403 Forbidden\r\n\r\n".to_vec(),
                stderr: Vec::new(),
            },
            termination: Termination::TimedOut,
            duration: Duration::ZERO,
        };
        let endpoint = "https://api.github.com/repos/org/repo/actions/runs/7";
        assert_eq!(github_metadata_retry_reason(&capture, endpoint), None);
        capture.output.stdout.clear();
        assert_eq!(
            github_metadata_retry_reason(&capture, endpoint),
            Some(io::ErrorKind::TimedOut)
        );
        capture.termination = Termination::Cancelled;
        assert_eq!(github_metadata_retry_reason(&capture, endpoint), None);
    }

    #[cfg(unix)]
    #[test]
    fn official_cli_github_get_rejects_unpaired_304_and_records_rate_limit() {
        let temp = tempfile::tempdir().unwrap();
        let git = temp.path().join("fake-git");
        let gh = temp.path().join("fake-gh");
        write_executable_fixture(&git, "#!/bin/sh\nexit 0\n");
        write_executable_fixture(
            &gh,
            "#!/bin/sh\nprintf 'HTTP/2.0 304 Not Modified\\nETag: W/\"x\"\\r\\n\\r\\n'\nexit 1\n",
        );
        let mut runner = OfficialCli::new(git.clone(), gh.clone(), None, |spec, _| {
            spec.authorize_provider_read()?;
            Ok(())
        })
        .unwrap();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(2), 65536, &cancel).unwrap();
        let err = runner
            .execute(
                &provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7"),
                &budget,
            )
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("HTTP 304 without a matching in-process ETag"),
            "{err}"
        );

        // 403 rate-limit exhaustion blocks subsequent request immediately until reset.
        write_executable_fixture(
            &gh,
            "#!/bin/sh\nprintf 'HTTP/2.0 403 Forbidden\\nX-RateLimit-Remaining: 0\\r\\nX-RateLimit-Reset: 1899999999\\r\\n\\r\\n{\"message\":\"API rate limit exceeded\"}'\nexit 1\n",
        );
        let mut runner = OfficialCli::new(git, gh, None, |spec, _| {
            spec.authorize_provider_read()?;
            Ok(())
        })
        .unwrap();
        let tight_budget = Budget::new(Duration::from_millis(50), 65536, &cancel).unwrap();
        let first = runner
            .execute(
                &provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7"),
                &tight_budget,
            )
            .unwrap();
        assert_eq!(first.exit_code, 1);
        assert!(first.stdout.is_empty());
        let second = runner
            .execute(
                &provider::gh_spec(temp.path(), "repos/org/repo/actions/runs/7"),
                &tight_budget,
            )
            .unwrap_err();
        assert_eq!(second.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            second
                .to_string()
                .contains("rate_limit_reset_unix=1899999999")
        );
    }

    #[cfg(unix)]
    #[test]
    fn official_cli_github_rerun_classifies_http_status_without_leaking_body() {
        let temp = tempfile::tempdir().unwrap();
        let git = temp.path().join("fake-git");
        let gh = temp.path().join("fake-gh");
        write_executable_fixture(&git, "#!/bin/sh\nexit 0\n");

        let repo = Repository::new("org", "repo").unwrap();
        let sha = "a".repeat(40);
        let base = "b".repeat(40);
        let rerun = read_authorization::AuthorizedGithubWorkflowRerun::new(
            temp.path().to_path_buf(),
            repo,
            ".github/workflows/ci.yml".to_string(),
            77,
            1,
            sha,
            "refs/heads/agent/test/branch".to_string(),
            base,
        )
        .unwrap();
        let spec = rerun.command();
        let cancel = Cancellation::default();
        let budget = Budget::new(Duration::from_secs(2), 65536, &cancel).unwrap();

        for (http_line, exit_code, expected) in [
            ("HTTP/2.0 201 Created", 0, None),
            (
                "HTTP/2.0 403 Forbidden",
                1,
                Some((io::ErrorKind::PermissionDenied, "not authorized")),
            ),
            (
                "HTTP/2.0 500 Internal Server Error",
                1,
                Some((io::ErrorKind::ConnectionAborted, "transient HTTP 500")),
            ),
            (
                "HTTP/2.0 422 Unprocessable Entity",
                1,
                Some((io::ErrorKind::InvalidData, "rejected with HTTP 422")),
            ),
        ] {
            write_executable_fixture(
                &gh,
                &format!(
                    "#!/bin/sh\nprintf '{http_line}\\r\\n\\r\\n{{\"secret\":\"private-body\"}}'\nexit {exit_code}\n"
                ),
            );
            let mut runner = OfficialCli::new(git.clone(), gh.clone(), None, |s, _| {
                s.authorize_github_workflow_rerun()?;
                Ok(())
            })
            .unwrap();
            let result = runner.execute(&spec, &budget);
            match expected {
                None => {
                    let reply = result.unwrap();
                    assert_eq!(reply.exit_code, 0);
                }
                Some((kind, snippet)) => {
                    let err = result.unwrap_err();
                    assert_eq!(err.kind(), kind, "unexpected kind for {http_line}: {err}");
                    assert!(
                        err.to_string().contains(snippet),
                        "missing '{snippet}' in error for {http_line}: {err}"
                    );
                    assert!(
                        !err.to_string().contains("private-body"),
                        "leaked body for {http_line}: {err}"
                    );
                }
            }
        }
    }
}
