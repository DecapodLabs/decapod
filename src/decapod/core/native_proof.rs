//! Bounded execution adapter for independently reviewed, local-only proof plans.
//!
//! This module is NOT a YAML interpreter, command authorizer, OS sandbox, source
//! inventory planner or evidence importer. The trusted caller reviews substantive
//! direct invocations and their transitive tools. Imported workflow text must
//! never be converted directly to Invocation. No shell/eval interface exists.
//! Process groups cover ordinary children, not malicious setsid/double-fork
//! escapes. Daemonizing, external writes/network, credentials and publication
//! must be excluded by review or an upstream sandbox; they are unsupported here.
use super::bounded_process::{
    BoundedCommand, Cancellation, ProcessCapture, ProcessCheck, ProcessLimits, Termination,
    bounded_capture_with_group_grace,
};
use super::readiness_evidence::{
    self as evidence, ApplicabilityFacts, CheckKey, CheckKind, CheckResult, Conclusion, Dependency,
    ExpectedPlan, Failure, MaterialIdentity, Observation, Provider, Requirement, SuiteEvidence,
    material,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum NativePlatform {
    LinuxX86_64,
    LinuxAarch64,
    MacosX86_64,
    MacosAarch64,
    WindowsX86_64,
}
impl NativePlatform {
    pub fn current() -> io::Result<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("linux", "x86_64") => Ok(Self::LinuxX86_64),
            ("linux", "aarch64") => Ok(Self::LinuxAarch64),
            ("macos", "x86_64") => Ok(Self::MacosX86_64),
            ("macos", "aarch64") => Ok(Self::MacosAarch64),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "native execution platform has no supported adapter",
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum ExecutionPurpose {
    SourceCheck,
    ReleaseProof,
    CandidateBuild,
}

/// Reviewer assertion about the whole invocation, including subprocesses.
/// This is intentionally not Deserialize and is not a security sandbox claim.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum ReviewedCapabilities {
    LocalCheckWithOwnedScratch,
    /// Explicit repository policy, validated against the complete source,
    /// command and execution declaration digests before invocation selection.
    /// Its declared toolchain files are measured, not inferred complete. This
    /// is local command evidence and is not a sandbox or provider attestation.
    RepositoryDeclaredLocalCheck,
}

/// Values are passed as individual arguments, never interpreted as shell text.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub enum Value {
    Literal(String),
    ScratchPath(String),
    /// The reviewed lookup names and canonical targets are part of the
    /// invocation digest. The ephemeral scratch location is not.
    MeasuredPath {
        directories: String,
        links: BTreeMap<String, PathBuf>,
    },
}

/// Another direct command in the same reviewed check. It shares only the owned
/// scratch directory and the check's original time/output budgets. Environment
/// and working directory remain explicit for every command; no shell is used.
#[derive(Debug, Clone, Serialize)]
pub struct InvocationStep {
    pub program: PathBuf,
    pub arguments: Vec<Value>,
    pub directory: PathBuf,
    pub environment: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Invocation {
    pub platform: NativePlatform,
    pub program: PathBuf,
    /// Reviewed local toolchain closure (compiler, linker, runtime libraries,
    /// pinned SDK metadata). RepositoryDeclaredLocalCheck uses the explicit
    /// repository declaration rather than claiming independently inferred
    /// completeness. 'program' is reserved; the direct executable is always
    /// included automatically. No ambient discovery.
    pub toolchain_files: BTreeMap<String, PathBuf>,
    pub arguments: Vec<Value>,
    /// Repository-relative directory; '.' means the root.
    pub directory: PathBuf,
    /// Exact reviewed environment. Ambient environment is cleared.
    pub environment: BTreeMap<String, Value>,
    pub purpose: ExecutionPurpose,
    pub capabilities: ReviewedCapabilities,
    pub timeout_ms: u64,
    pub output_limit: usize,
    /// Files that MUST be produced in this check's fresh owned scratch directory.
    pub artifacts: BTreeSet<String>,
    /// Ordered substantive commands after the first. Empty retains the existing
    /// single-command digest. Artifacts are checked after the complete sequence.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub following: Vec<InvocationStep>,
}
impl Invocation {
    pub fn digest(&self) -> io::Result<String> {
        json_digest(self)
    }
}

/// Policy-selected input inventories, independent of observed successes.
/// Actual file bytes/modes and Git revisions/history are measured at each capture.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityInputs {
    pub root: PathBuf,
    pub git_program: PathBuf,
    /// Stable repository identity from trusted project context, not a receipt.
    pub repository: String,
    pub base_branch: String,
    /// Exact local ref for the accepted base, such as refs/remotes/origin/master.
    pub accepted_base_ref: String,
    pub declared_untracked: BTreeSet<String>,
    pub configuration: BTreeSet<String>,
    pub workflows: BTreeSet<String>,
    pub candidate_inputs: BTreeSet<String>,
}

/// Ownership seam: caller prepares a standalone Git copy/dirty overlay inside
/// a newly allocated TempDir, detaches it at source H, and transfers ownership.
/// Linked worktrees, symlinked metadata and mutable source roots are rejected.
/// Preparing it must not change source refs/index/control-plane state.
#[derive(Debug)]
pub struct OwnedExecutionSnapshot {
    storage: tempfile::TempDir,
    root: PathBuf,
}
impl OwnedExecutionSnapshot {
    pub fn prepared(storage: tempfile::TempDir, checkout: &Path) -> io::Result<Self> {
        let root = contained(storage.path(), checkout, false)?;
        if !root.is_dir() || root.canonicalize()? != root {
            return Err(invalid("snapshot checkout must be an owned directory"));
        }
        let metadata = fs::symlink_metadata(root.join(".git"))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(invalid(
                "snapshot requires standalone .git directory, not a linked worktree",
            ));
        }
        if root.join(".git/objects/info/alternates").exists() {
            return Err(invalid("snapshot may not share an alternate object store"));
        }
        Ok(Self { storage, root })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SuiteLimits {
    pub timeout: Duration,
    pub max_checks: usize,
    pub max_hashed_bytes: u64,
    pub max_output_bytes: usize,
    pub git_output_limit: usize,
}

#[derive(Debug)]
pub struct CheckDiagnostic {
    pub key: CheckKey,
    pub duration: Duration,
    pub termination: Termination,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub error: Option<String>,
    pub steps: Vec<StepDiagnostic>,
}

#[derive(Debug, Serialize)]
pub struct StepDiagnostic {
    pub index: usize,
    pub duration_ms: u128,
    pub termination: String,
    pub exit_code: Option<i32>,
    pub stdout_digest: String,
    pub stderr_digest: String,
    pub error: Option<String>,
}

#[derive(Debug)]
pub struct NativeRun {
    pub evidence: SuiteEvidence,
    pub diagnostics: Vec<CheckDiagnostic>,
    /// Set if execution stops early or post-run capture/cleanup cannot complete.
    /// Callers MUST fail closed on this field, even before calling verify().
    pub failure: Option<String>,
}

/// Wall-clock ceiling for lightweight local Git metadata queries
/// (`rev-parse`, `ls-tree`, `diff-tree`, `ls-files`, `for-each-ref`, etc.).
pub(crate) const METADATA_GIT_QUERY_TIMEOUT: Duration = Duration::from_secs(60);
/// Wall-clock ceiling for heavy local Git object-materialization operations
/// (`bundle create`, `bundle unbundle`, `archive`, `checkout`, `read-tree`,
/// `hash-object`, `index-pack`, `pack-objects`, `unpack-objects`) on multi-GiB
/// repositories under disk/CPU contention (#2817). Always clamped to the outer
/// `Budget::remaining()` deadline so execution remains strictly bounded.
pub(crate) const MATERIALIZATION_GIT_QUERY_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitQueryClass {
    Metadata,
    Materialization,
}

impl GitQueryClass {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Materialization => "materialization",
        }
    }
}

pub(crate) fn classify_git_query(args: &[&str]) -> GitQueryClass {
    match args {
        ["bundle", "create" | "unbundle" | "verify", ..]
        | ["archive", ..]
        | ["checkout", ..]
        | ["read-tree", ..]
        | ["hash-object", ..]
        | ["index-pack", ..]
        | ["pack-objects", ..]
        | ["unpack-objects", ..] => GitQueryClass::Materialization,
        _ => GitQueryClass::Metadata,
    }
}

#[cfg(test)]
pub(crate) fn git_query_timeout_cap(args: &[&str], remaining: Duration) -> Duration {
    let cap = match classify_git_query(args) {
        GitQueryClass::Metadata => METADATA_GIT_QUERY_TIMEOUT,
        GitQueryClass::Materialization => MATERIALIZATION_GIT_QUERY_TIMEOUT,
    };
    remaining.min(cap)
}

fn format_git_subcommand(args: &[&str]) -> String {
    match args {
        [] => "<empty>".to_string(),
        [first] => (*first).to_string(),
        [first, second, ..] => format!("{first} {second}"),
    }
}

fn git_termination_error_kind(termination: Termination) -> io::ErrorKind {
    match termination {
        Termination::TimedOut => io::ErrorKind::TimedOut,
        Termination::Cancelled => io::ErrorKind::Interrupted,
        Termination::Exited | Termination::OutputLimit => io::ErrorKind::Other,
    }
}

struct Budget<'a> {
    deadline: Instant,
    cancel: &'a Cancellation,
    remaining_bytes: u64,
    git_program: PathBuf,
    git_output_limit: usize,
    metadata_git_timeout: Duration,
    materialization_git_timeout: Duration,
}
impl<'a> Budget<'a> {
    fn new(
        deadline: Instant,
        cancel: &'a Cancellation,
        remaining_bytes: u64,
        git_program: PathBuf,
        git_output_limit: usize,
    ) -> Self {
        Self {
            deadline,
            cancel,
            remaining_bytes,
            git_program,
            git_output_limit,
            metadata_git_timeout: METADATA_GIT_QUERY_TIMEOUT,
            materialization_git_timeout: MATERIALIZATION_GIT_QUERY_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_git_timeouts(mut self, metadata: Duration, materialization: Duration) -> Self {
        self.metadata_git_timeout = metadata;
        self.materialization_git_timeout = materialization;
        self
    }

    fn git_timeout_for(&self, args: &[&str]) -> io::Result<(GitQueryClass, Duration)> {
        let class = classify_git_query(args);
        let cap = match class {
            GitQueryClass::Metadata => self.metadata_git_timeout,
            GitQueryClass::Materialization => self.materialization_git_timeout,
        };
        let timeout = self.remaining()?.min(cap);
        Ok((class, timeout))
    }

    fn remaining(&self) -> io::Result<Duration> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "native suite cancelled",
            ));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::TimedOut, "native suite deadline exceeded")
            })
    }
    fn hash_file(&mut self, path: &Path) -> io::Result<String> {
        self.remaining()?;
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(invalid("expected a regular, non-symlink file"));
        }
        if metadata.len() > self.remaining_bytes {
            return Err(invalid("suite hashing byte budget exceeded"));
        }
        // O_NOFOLLOW prevents replacement with a symlink between inspection/open.
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("file changed type during open"));
        }
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            self.remaining()?;
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            self.remaining_bytes = self
                .remaining_bytes
                .checked_sub(n as u64)
                .ok_or_else(|| invalid("suite hashing byte budget exceeded"))?;
            hash.update(&buffer[..n]);
        }
        self.remaining()?;
        Ok(format!("sha256:{:x}", hash.finalize()))
    }
    fn git(&mut self, root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
        self.git_bounded(root, args, None)
    }
    fn control_bytes(&mut self, path: &Path, limit: u64) -> io::Result<Vec<u8>> {
        self.remaining()?;
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("control input is not a regular file"));
        }
        let cap = limit.min(self.remaining_bytes);
        let mut bytes = Vec::new();
        file.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
        self.remaining_bytes = self
            .remaining_bytes
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| invalid("control input byte budget exceeded"))?;
        if bytes.len() as u64 > cap {
            return Err(invalid("control input exceeds bound"));
        }
        self.remaining()?;
        Ok(bytes)
    }
    // Preparation writes are only to freshly owned snapshot paths. The file
    // limit is child-local and prevents a bundle/index-pack file from exceeding
    // its allotted disk budget before the caller can inspect it.
    fn git_bounded(
        &mut self,
        root: &Path,
        args: &[&str],
        max_file_bytes: Option<u64>,
    ) -> io::Result<Vec<u8>> {
        self.git_accepted(root, args, max_file_bytes, &[0])
    }
    fn git_command(&self, root: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(&self.git_program);
        command
            .arg("--no-optional-locks")
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "protocol.allow=never",
                "-c",
                "submodule.recurse=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
            ])
            .args(args)
            .current_dir(root)
            .env_clear()
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_PROTOCOL_FROM_USER", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1");
        command
    }
    fn git_accepted(
        &mut self,
        root: &Path,
        args: &[&str],
        max_file_bytes: Option<u64>,
        accepted: &[i32],
    ) -> io::Result<Vec<u8>> {
        let (class, timeout) = self.git_timeout_for(args)?;
        let mut command = self.git_command(root, args);
        #[cfg(unix)]
        if let Some(limit) = max_file_bytes {
            use std::os::unix::process::CommandExt;
            unsafe {
                command.pre_exec(move || {
                    let limit = libc::rlimit {
                        rlim_cur: limit as libc::rlim_t,
                        rlim_max: limit as libc::rlim_t,
                    };
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let result = command.bounded_capture(
            ProcessLimits {
                timeout,
                max_output_bytes: self.git_output_limit,
            },
            self.cancel,
        )?;
        if result.termination != Termination::Exited
            || !result
                .output
                .status
                .code()
                .is_some_and(|code| accepted.contains(&code))
        {
            let subcommand = format_git_subcommand(args);
            return Err(io::Error::new(
                git_termination_error_kind(result.termination),
                format!(
                    "bounded material Git query failed: {:?} (subcommand='{}', class={}, exit={:?}, elapsed_ms={}, timeout_ms={})",
                    result.termination,
                    subcommand,
                    class.as_str(),
                    result.output.status.code(),
                    result.duration.as_millis(),
                    timeout.as_millis(),
                ),
            ));
        }
        self.remaining()?;
        Ok(result.output.stdout)
    }
    /// Stream stdout from a bounded local Git query directly to `on_stdout`,
    /// deducting exact streamed bytes from `self.remaining_bytes` rather than
    /// buffering full blob payloads against `self.git_output_limit`.
    fn git_stream_stdout(
        &mut self,
        root: &Path,
        args: &[&str],
        budget_error: &'static str,
        on_stdout: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<u64> {
        let (class, timeout) = self.git_timeout_for(args)?;
        if self.remaining_bytes == 0 {
            return Err(invalid(budget_error));
        }
        let mut command = self.git_command(root, args);
        let result = command.bounded_stream_stdout(
            crate::core::bounded_process::StreamLimits {
                timeout,
                max_stream_bytes: self.remaining_bytes,
                max_stderr_bytes: self.git_output_limit,
            },
            self.cancel,
            on_stdout,
        )?;
        if result.termination == Termination::OutputLimit {
            if result.stderr.len() >= self.git_output_limit {
                let subcommand = format_git_subcommand(args);
                return Err(io::Error::other(format!(
                    "bounded material Git query failed: OutputLimit (subcommand='{}', class={}, elapsed_ms={}, timeout_ms={})",
                    subcommand,
                    class.as_str(),
                    result.duration.as_millis(),
                    timeout.as_millis(),
                )));
            }
            return Err(invalid(budget_error));
        }
        if result.termination != Termination::Exited || result.status.code() != Some(0) {
            let subcommand = format_git_subcommand(args);
            return Err(io::Error::new(
                git_termination_error_kind(result.termination),
                format!(
                    "bounded material Git query failed: {:?} (subcommand='{}', class={}, exit={:?}, elapsed_ms={}, timeout_ms={})",
                    result.termination,
                    subcommand,
                    class.as_str(),
                    result.status.code(),
                    result.duration.as_millis(),
                    timeout.as_millis(),
                ),
            ));
        }
        self.remaining_bytes = self
            .remaining_bytes
            .checked_sub(result.stdout_bytes)
            .ok_or_else(|| invalid(budget_error))?;
        self.remaining()?;
        Ok(result.stdout_bytes)
    }
}
impl material::CaptureIo for Budget<'_> {
    fn git(&mut self, root: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
        Budget::git(self, root, args)
    }
    fn file_digest(&mut self, path: &Path) -> io::Result<String> {
        self.hash_file(path)
    }
    fn checkpoint(&mut self) -> io::Result<()> {
        self.remaining().map(|_| ())
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
fn json_digest(value: &impl Serialize) -> io::Result<String> {
    evidence::digest(value).map_err(io::Error::other)
}
fn bytes_digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn text(bytes: Vec<u8>) -> io::Result<String> {
    String::from_utf8(bytes)
        .map(|s| s.trim().to_owned())
        .map_err(|_| invalid("non-UTF-8 Git identity"))
}
fn relative(path: &Path, allow_root: bool) -> bool {
    if path.to_str().is_none_or(|p| p.contains(['\\', '\0'])) {
        return false;
    }
    (allow_root && path == Path::new("."))
        || (!path.as_os_str().is_empty()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(p) if p != ".git" && p != ".decapod")))
}
fn contained(root: &Path, path: &Path, allow_root: bool) -> io::Result<PathBuf> {
    if !relative(path, allow_root) {
        return Err(invalid("unsafe repository-relative path"));
    }
    let mut current = root.to_path_buf();
    if path != Path::new(".") {
        for component in path.components() {
            current.push(component);
            if fs::symlink_metadata(&current)?.file_type().is_symlink() {
                return Err(invalid("symlink path in execution input"));
            }
        }
    }
    Ok(current)
}

fn group_digest(
    material: &material::WorkingMaterial,
    paths: &BTreeSet<String>,
) -> io::Result<String> {
    if paths.is_empty() {
        return Err(invalid("empty independently reviewed identity inventory"));
    }
    let mut entries = BTreeMap::new();
    for path in paths {
        let entry = material
            .files
            .get(path)
            .filter(|e| e.content_digest.is_some())
            .ok_or_else(|| invalid(format!("missing bound input: {path}")))?;
        entries.insert(path, entry);
    }
    json_digest(&entries)
}

fn capture_identity(
    inputs: &IdentityInputs,
    invocations: &BTreeMap<CheckKey, Invocation>,
    budget: &mut Budget<'_>,
) -> io::Result<MaterialIdentity> {
    capture_identity_with_toolchains(inputs, budget, |budget| {
        invocations
            .iter()
            .map(|(key, invocation)| Ok((key.clone(), measured_toolchain(invocation, budget)?)))
            .collect()
    })
}

// Both live execution and read-only applicability use this same identity formula.
fn capture_identity_with_toolchains(
    inputs: &IdentityInputs,
    budget: &mut Budget<'_>,
    measure: impl FnOnce(&mut Budget<'_>) -> io::Result<BTreeMap<CheckKey, String>>,
) -> io::Result<MaterialIdentity> {
    let material = material::capture_with_io(&inputs.root, &inputs.declared_untracked, budget)?;
    let accepted_base_revision = text(budget.git(
        &inputs.root,
        &[
            "rev-parse",
            "--verify",
            &format!("{}^{{commit}}", inputs.accepted_base_ref),
        ],
    )?)?;
    let range = format!("{accepted_base_revision}..{}", material.head_revision);
    let history = budget.git(
        &inputs.root,
        &[
            "log",
            "--no-decorate",
            "--no-show-signature",
            "--format=raw",
            "--topo-order",
            &range,
            "--",
        ],
    )?;
    let toolchain = measure(budget)?;
    let git_identity = budget.hash_file(&inputs.git_program)?;
    let mut configuration_digest = group_digest(&material, &inputs.configuration)?;
    // Re-read the selected SQLite projection at EVERY identity capture. Its
    // source/DB join is not a cross-store transaction; changes invalidate the
    // before/after identity and receipt applicability instead.
    let config_path = ".decapod/config.toml";
    let entries = budget.git(
        &inputs.root,
        &["ls-tree", "-z", &accepted_base_revision, "--", config_path],
    )?;
    let accepted_bytes = if entries.is_empty() {
        Vec::new()
    } else {
        budget.git(
            &inputs.root,
            &["show", &format!("{accepted_base_revision}:{config_path}")],
        )?
    };
    let accepted = crate::core::intent_reconcile::selected::configuration(&accepted_bytes)?;
    let candidate = if inputs.root.join(config_path).exists() {
        crate::core::intent_reconcile::selected::configuration(
            &budget.control_bytes(&inputs.root.join(config_path), 65536)?,
        )?
    } else {
        Default::default()
    };
    if accepted.selected_work.is_some() || candidate.selected_work.is_some() {
        if !entries.starts_with(b"100644 blob ") {
            return Err(invalid(
                "accepted selected policy must be a regular tracked config blob",
            ));
        }
        let governance: serde_json::Value = serde_json::from_slice(&budget.control_bytes(
            &inputs.root.join(".decapod/governance.json"),
            16 * 1024 * 1024,
        )?)
        .map_err(io::Error::other)?;
        let report = crate::core::intent_reconcile::selected::admission(
            &inputs.root,
            &accepted_base_revision,
            &candidate,
            &accepted,
            &governance,
            crate::core::validation_rules::EvaluationPhase::Validation,
        )
        .map_err(io::Error::other)?;
        configuration_digest = json_digest(&(
            configuration_digest,
            report
                .as_ref()
                .map(|r| (&r.source_commit, &r.source_revision, &r.roots)),
            governance.pointer("/sections/plan"),
            governance.pointer("/sections/trajectory/task_id"),
        ))?;
    }
    let identity = MaterialIdentity {
        repository: inputs.repository.clone(),
        work_branch: material.work_branch.clone(),
        head_revision: material.head_revision.clone(),
        base_branch: inputs.base_branch.clone(),
        accepted_base_revision,
        history_digest: json_digest(&(
            bytes_digest(&history),
            filtered_index(inputs, budget)?,
            tag_refs(&inputs.root, budget)?,
        ))?,
        tree_digest: material.content_digest().map_err(io::Error::other)?,
        configuration_digest,
        workflow_digest: group_digest(&material, &inputs.workflows)?,
        toolchain_digest: json_digest(&(git_identity, toolchain.into_iter().collect::<Vec<_>>()))?,
        candidate_digest: group_digest(&material, &inputs.candidate_inputs)?,
    };
    budget.remaining()?;
    Ok(identity)
}

/// Measured direct executable identity. Transitive compilers/images/libraries
/// must additionally be pinned and verified by the planner's execution profile.
pub fn executable_digest(program: &Path) -> io::Result<String> {
    // Convenience for trusted planning, deliberately bounded in bytes and time.
    let cancel = Cancellation::default();
    let mut budget = Budget::new(
        Instant::now() + Duration::from_secs(15),
        &cancel,
        1024 * 1024 * 1024,
        PathBuf::new(),
        1,
    );
    budget.hash_file(program)
}

/// Read-only references to the exact tool closure selected by the live planner.
/// This value has no arguments, environment, command execution or authority seam.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolchainInputs {
    program: PathBuf,
    files: BTreeMap<String, PathBuf>,
    following_programs: Vec<PathBuf>,
}
impl From<&Invocation> for ToolchainInputs {
    fn from(invocation: &Invocation) -> Self {
        Self {
            program: invocation.program.clone(),
            files: invocation.toolchain_files.clone(),
            following_programs: invocation
                .following
                .iter()
                .map(|step| step.program.clone())
                .collect(),
        }
    }
}
fn measured_toolchain(invocation: &Invocation, budget: &mut Budget<'_>) -> io::Result<String> {
    measured_toolchain_inputs(&ToolchainInputs::from(invocation), |path| {
        budget.hash_file(path)
    })
}
fn measured_toolchain_inputs(
    inputs: &ToolchainInputs,
    mut hash_file: impl FnMut(&Path) -> io::Result<String>,
) -> io::Result<String> {
    let mut files = BTreeMap::new();
    files.insert("program".to_string(), hash_file(&inputs.program)?);
    for (name, path) in &inputs.files {
        if name.trim().is_empty()
            || name == "program"
            || !path.is_absolute()
            || path.canonicalize()? != *path
        {
            return Err(invalid(
                "invalid independently reviewed toolchain inventory",
            ));
        }
        files.insert(name.clone(), hash_file(path)?);
    }
    if inputs.following_programs.is_empty() {
        // Preserve existing single-command toolchain identities and labels.
        json_digest(&files)
    } else {
        let programs: Vec<_> = inputs
            .following_programs
            .iter()
            .map(|program| hash_file(program))
            .collect::<io::Result<_>>()?;
        json_digest(&(files, programs))
    }
}

/// Measure the planner-selected toolchain closure. Completeness of that closure
/// is a planner/reviewer obligation; unsupported ambient dependencies must fail
/// there rather than be silently omitted here.
pub fn toolchain_digest(invocation: &Invocation) -> io::Result<String> {
    let cancel = Cancellation::default();
    toolchain_digest_bounded(invocation, Duration::from_secs(15), &cancel)
}

/// Production callers carry their original remaining budget and cancellation
/// through tool measurement instead of granting every command a fresh 15 s.
pub fn toolchain_digest_bounded(
    invocation: &Invocation,
    timeout: Duration,
    cancel: &Cancellation,
) -> io::Result<String> {
    let timeout = timeout.min(Duration::from_secs(15));
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(timeout)
            .ok_or_else(|| invalid("toolchain measurement deadline overflow"))?,
        cancel,
        1024 * 1024 * 1024,
        PathBuf::new(),
        1,
    );
    measured_toolchain(invocation, &mut budget)
}

/// Identify a tool's container format and architecture from its header bytes
/// so a rejection names the actual file instead of a generic wrong-magic error.
fn describe_executable(program: &Path) -> io::Result<String> {
    let mut header = [0u8; 32];
    let read = std::fs::File::open(program)?.read(&mut header)?;
    let header = &header[..read];
    if header.starts_with(b"#!") {
        return Ok("script".to_string());
    }
    if header.len() >= 20 && header.starts_with(b"\x7fELF") {
        let class = match header[4] {
            1 => "32-bit",
            2 => "64-bit",
            _ => "unknown-class",
        };
        let machine = if header[5] == 1 {
            u16::from_le_bytes([header[18], header[19]])
        } else {
            u16::from_be_bytes([header[18], header[19]])
        };
        let arch = match machine {
            0x3E => "x86_64",
            0xB7 => "arm64",
            0x28 => "arm",
            0xF3 => "riscv64",
            0x08 => "mips",
            0x15 => "powerpc64",
            _ => "unknown-arch",
        };
        return Ok(format!("ELF {arch} ({class})"));
    }
    if header.len() >= 8
        && matches!(
            &header[..4],
            [0xfe, 0xed, 0xfa, 0xce]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xce, 0xfa, 0xed, 0xfe]
                | [0xcf, 0xfa, 0xed, 0xfe]
        )
    {
        let little = matches!(
            &header[..4],
            [0xce, 0xfa, 0xed, 0xfe] | [0xcf, 0xfa, 0xed, 0xfe]
        );
        let cpu = if little {
            u32::from_le_bytes(header[4..8].try_into().unwrap())
        } else {
            u32::from_be_bytes(header[4..8].try_into().unwrap())
        };
        let arch = match cpu {
            0x0100_0007 => "x86_64",
            0x0100_000C => "arm64",
            7 => "x86",
            12 => "arm",
            _ => "unknown-arch",
        };
        return Ok(format!("Mach-O {arch}"));
    }
    if header.len() >= 12
        && matches!(
            &header[..4],
            [0xca, 0xfe, 0xba, 0xbe] | [0xbe, 0xba, 0xfe, 0xca]
        )
    {
        let little = matches!(&header[..4], [0xbe, 0xba, 0xfe, 0xca]);
        let cpu = if little {
            u32::from_le_bytes(header[8..12].try_into().unwrap())
        } else {
            u32::from_be_bytes(header[8..12].try_into().unwrap())
        };
        let arch = match cpu {
            0x0100_0007 => "x86_64",
            0x0100_000C => "arm64",
            7 => "x86",
            12 => "arm",
            _ => "unknown-arch",
        };
        return Ok(format!("Mach-O fat binary (first arch {arch})"));
    }
    Ok("unknown format".to_string())
}

/// The container format and architecture the current host's native
/// validation accepts, used to state the expectation in rejection messages.
fn native_expected_tool() -> io::Result<&'static str> {
    Ok(match NativePlatform::current()? {
        NativePlatform::LinuxX86_64 => "ELF x86_64",
        NativePlatform::LinuxAarch64 => "ELF arm64",
        NativePlatform::MacosX86_64 => "Mach-O x86_64",
        NativePlatform::MacosAarch64 => "Mach-O arm64",
        NativePlatform::WindowsX86_64 => "native Windows executable",
    })
}

/// Typed executable-format or native-platform mismatch raised during native
/// invocation validation (#1544, #1892).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncompatibleNativeExecutableError {
    pub check: Option<String>,
    pub message: String,
}

impl std::fmt::Display for IncompatibleNativeExecutableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(check) = &self.check {
            write!(f, "{check}: {}", self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for IncompatibleNativeExecutableError {}

fn incompatible_executable_error(
    kind: io::ErrorKind,
    check: Option<String>,
    message: String,
) -> io::Error {
    io::Error::new(kind, IncompatibleNativeExecutableError { check, message })
}

fn native_executable(program: &Path) -> io::Result<()> {
    if !program.is_absolute() || program.canonicalize()? != program {
        return Err(invalid("tool must be an absolute canonical path"));
    }
    let metadata = fs::symlink_metadata(program)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(invalid("tool must be a regular native executable"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(invalid("tool is not executable"));
        }
    }
    let mut magic = [0; 4];
    std::fs::File::open(program)?.read_exact(&mut magic)?;
    #[cfg(target_os = "linux")]
    if magic != *b"\x7fELF" {
        return Err(incompatible_executable_error(
            io::ErrorKind::InvalidInput,
            None,
            format!(
                "{} is {}; native Linux validation requires {}",
                program.display(),
                describe_executable(program)?,
                native_expected_tool()?
            ),
        ));
    }
    #[cfg(target_os = "macos")]
    if ![
        [0xfe, 0xed, 0xfa, 0xce],
        [0xfe, 0xed, 0xfa, 0xcf],
        [0xce, 0xfa, 0xed, 0xfe],
        [0xcf, 0xfa, 0xed, 0xfe],
        [0xca, 0xfe, 0xba, 0xbe],
        [0xbe, 0xba, 0xfe, 0xca],
    ]
    .contains(&magic)
    {
        return Err(incompatible_executable_error(
            io::ErrorKind::InvalidInput,
            None,
            format!(
                "{} is {}; native macOS validation requires {}",
                program.display(),
                describe_executable(program)?,
                native_expected_tool()?
            ),
        ));
    }
    Ok(())
}

fn validate_invocation(
    invocation: &Invocation,
    inputs: &IdentityInputs,
    budget: &mut Budget<'_>,
    self_digest: &str,
) -> io::Result<()> {
    if invocation.following.len() > 63 {
        return Err(invalid("native check exceeds 64 direct commands"));
    }
    for step in &invocation.following {
        let direct = Invocation {
            platform: invocation.platform,
            program: step.program.clone(),
            toolchain_files: BTreeMap::new(),
            arguments: step.arguments.clone(),
            directory: step.directory.clone(),
            environment: step.environment.clone(),
            purpose: ExecutionPurpose::SourceCheck,
            capabilities: invocation.capabilities,
            timeout_ms: invocation.timeout_ms,
            output_limit: invocation.output_limit,
            artifacts: BTreeSet::new(),
            following: Vec::new(),
        };
        validate_invocation(&direct, inputs, budget, self_digest)?;
    }
    if invocation.platform != NativePlatform::current()? {
        return Err(incompatible_executable_error(
            io::ErrorKind::Unsupported,
            None,
            "reviewed execution profile requires a different platform".to_string(),
        ));
    }
    native_executable(&invocation.program)?;
    if invocation.program.starts_with(&inputs.root) {
        return Err(invalid(
            "proof executable must not come from mutable source worktree",
        ));
    }
    if !invocation.program.is_absolute() || invocation.program.canonicalize()? != invocation.program
    {
        return Err(invalid(
            "program must be an absolute canonical executable path",
        ));
    }
    let metadata = fs::metadata(&invocation.program)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
            return Err(invalid("tool is not executable"));
        }
    }
    let name = invocation
        .program
        .file_name()
        .and_then(|p| p.to_str())
        .ok_or_else(|| invalid("non-UTF-8 program"))?;
    if [
        "sh",
        "bash",
        "dash",
        "zsh",
        "fish",
        "cmd",
        "powershell",
        "pwsh",
        "env",
        "sudo",
        "su",
        "ssh",
        "xargs",
        "timeout",
        "docker",
        "podman",
        "decapod",
        "decapod-native-proof",
    ]
    .contains(&name)
        || (invocation.capabilities != ReviewedCapabilities::RepositoryDeclaredLocalCheck
            && (name == "make"
                || name.starts_with("python")
                || name.starts_with("node")
                || name.starts_with("perl")
                || name.starts_with("ruby")))
    {
        return Err(invalid(
            "shell, interpreter, wrapper or recursive validator invocation is unsupported",
        ));
    }
    let this = std::env::current_exe()?.canonicalize()?;
    if invocation.program == this || budget.hash_file(&invocation.program)? == self_digest {
        return Err(invalid("recursive self invocation is forbidden"));
    }
    if !contained(&inputs.root, &invocation.directory, true)?.is_dir() {
        return Err(invalid("working directory is not a directory"));
    }
    if invocation.timeout_ms == 0
        || invocation.output_limit == 0
        || invocation.output_limit > 64 * 1024 * 1024
    {
        return Err(invalid("invalid per-check budget"));
    }
    if invocation.purpose == ExecutionPurpose::CandidateBuild && invocation.artifacts.is_empty() {
        return Err(invalid("candidate build must produce an artifact"));
    }
    for (argument_index, value) in invocation
        .arguments
        .iter()
        .enumerate()
        .map(|(index, value)| (Some(index), value))
        .chain(invocation.environment.values().map(|value| (None, value)))
    {
        // Naming the candidate artifact is not executing the controller. Keep
        // every actual self invocation forbidden, including renamed binaries.
        let candidate_binary_name = argument_index.is_some_and(|index| {
            name == "cargo"
                && index > 0
                && invocation.arguments.first() == Some(&Value::Literal("build".into()))
                && invocation.arguments[index - 1] == Value::Literal("--bin".into())
        });
        match value {
            Value::Literal(value)
                if value.contains('\0')
                    || matches!(
                        value.as_str(),
                        "validate" | "validate.run" | "publish" | "deploy" | "push" | "upload"
                    )
                    || (value == "decapod" && !candidate_binary_name) =>
            {
                return Err(invalid(
                    "recursive validation/publication or malformed argument",
                ));
            }
            Value::MeasuredPath { links, .. }
                if argument_index.is_some()
                    || invocation.capabilities
                        != ReviewedCapabilities::RepositoryDeclaredLocalCheck
                    || !invocation.following.is_empty()
                    || links.len() > 4096
                    || links.iter().any(|(name, target)| {
                        name.contains('\0')
                            || Path::new(name).file_name() != Some(std::ffi::OsStr::new(name))
                            || !target.is_absolute()
                            || (target != &invocation.program
                                && !invocation
                                    .toolchain_files
                                    .values()
                                    .any(|file| file == target))
                    }) =>
            {
                return Err(invalid("invalid measured repository PATH"));
            }
            Value::ScratchPath(path) if !relative(Path::new(path), false) => {
                return Err(invalid("invalid scratch path"));
            }
            _ => {}
        }
    }
    for (key, value) in &invocation.environment {
        let upper = key.to_ascii_uppercase();
        if key.is_empty()
            || (key != "PATH" && matches!(value, Value::MeasuredPath { .. }))
            || key.contains(['=', '\0'])
            || ["TMPDIR", "TMP", "TEMP", "DECAPOD_NATIVE_PROOF_ACTIVE"].contains(&key.as_str())
            || ["TOKEN", "PASSWORD", "SECRET", "CREDENTIAL"]
                .iter()
                .any(|word| upper.contains(word))
        {
            return Err(invalid("unsafe or reserved execution environment key"));
        }
    }
    for artifact in &invocation.artifacts {
        if !relative(Path::new(artifact), false) {
            return Err(invalid("invalid artifact path"));
        }
    }
    Ok(())
}

fn expand(value: &Value, scratch: &Path) -> std::ffi::OsString {
    match value {
        Value::Literal(v) => v.into(),
        Value::ScratchPath(v) => scratch.join(v).into_os_string(),
        Value::MeasuredPath { .. } => scratch.join("measured-bin").into_os_string(),
    }
}

fn prepare_measured_path(invocation: &Invocation, scratch: &Path) -> io::Result<()> {
    if let Some(Value::MeasuredPath { links, .. }) = invocation.environment.get("PATH") {
        #[cfg(unix)]
        {
            let bin = scratch.join("measured-bin");
            fs::create_dir(&bin)?;
            for (name, target) in links {
                std::os::unix::fs::symlink(target, bin.join(name))?;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (links, scratch);
            return Err(invalid("measured PATH requires Unix symlinks"));
        }
    }
    Ok(())
}

fn verify_measured_path(invocation: &Invocation, scratch: &Path) -> io::Result<()> {
    let Some(Value::MeasuredPath { links, .. }) = invocation.environment.get("PATH") else {
        return Ok(());
    };
    let bin = scratch.join("measured-bin");
    if !fs::symlink_metadata(&bin)?.is_dir() {
        return Err(invalid("measured PATH directory replaced"));
    }
    let mut count = 0;
    for entry in fs::read_dir(bin)? {
        let entry = entry?;
        let name = entry.file_name();
        let target = fs::read_link(entry.path())?;
        if name.to_str().and_then(|key| links.get(key)) != Some(&target) {
            return Err(invalid("measured PATH link changed"));
        }
        count += 1;
    }
    if count != links.len() {
        return Err(invalid("measured PATH link missing"));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn execute_commands(
    command_label: &str,
    invocation: &Invocation,
    snapshot: &OwnedExecutionSnapshot,
    scratch: &Path,
    budget: &mut Budget<'_>,
    remaining_output: usize,
    expected_toolchain: &str,
    process_check: &mut Option<ProcessCheck<'_>>,
) -> io::Result<(ProcessCapture, Vec<StepDiagnostic>, Option<String>)> {
    let _active_cmd_guard = crate::core::validate::ActiveValidationCommandGuard::enter(format!(
        "native_proof:{command_label}"
    ));
    let started = Instant::now();
    let deadline = started
        .checked_add(
            budget
                .remaining()?
                .min(Duration::from_millis(invocation.timeout_ms)),
        )
        .ok_or_else(|| invalid("native check deadline overflow"))?;
    let mut captured: Option<ProcessCapture> = None;
    let mut steps = Vec::new();
    let mut execution_error = None;
    let first = InvocationStep {
        program: invocation.program.clone(),
        arguments: invocation.arguments.clone(),
        directory: invocation.directory.clone(),
        environment: invocation.environment.clone(),
    };
    // One allowance for the whole check, rather than one fresh allowance per
    // command. BoundedCommand's ceiling is per stream, so retain that distinction.
    let stream_limit = invocation.output_limit.min(remaining_output / 2);
    prepare_measured_path(invocation, scratch)?;
    verify_measured_path(invocation, scratch)?;
    for (index, step) in std::iter::once(&first)
        .chain(&invocation.following)
        .enumerate()
    {
        if let Some(previous) = &mut captured {
            if budget.cancel.is_cancelled() {
                previous.termination = Termination::Cancelled;
                break;
            }
            if Instant::now() >= deadline {
                previous.termination = Termination::TimedOut;
                break;
            }
        }
        let used = captured.as_ref().map_or(0, |previous| {
            previous
                .output
                .stdout
                .len()
                .max(previous.output.stderr.len())
        });
        let Some(allowance) = stream_limit.checked_sub(used).filter(|n| *n > 0) else {
            if let Some(previous) = &mut captured {
                previous.termination = Termination::OutputLimit;
                break;
            }
            return Err(invalid("native check output budget exhausted"));
        };
        let step_started = Instant::now();
        let next = (|| -> io::Result<ProcessCapture> {
            // Both callers measure immediately before entry. Recheck between
            // commands without adding another closure pass to existing single
            // commands and consuming their historical hashing allowance.
            if index > 0 {
                if measured_toolchain(invocation, budget)? != expected_toolchain {
                    return Err(invalid("sequence tool changed after preflight"));
                }
                verify_measured_path(invocation, scratch)?;
            }
            // Hashing and preparation consume the original deadline too.
            let timeout = budget
                .remaining()?
                .min(deadline.saturating_duration_since(Instant::now()));
            if timeout.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "native check deadline exceeded",
                ));
            }
            let mut command = Command::new(&step.program);
            command
                .current_dir(contained(&snapshot.root, &step.directory, true)?)
                .env_clear();
            for argument in &step.arguments {
                command.arg(expand(argument, scratch));
            }
            for (key, value) in &step.environment {
                command.env(key, expand(value, scratch));
            }
            command
                .env("TMPDIR", scratch)
                .env("TMP", scratch)
                .env("TEMP", scratch)
                .env("DECAPOD_NATIVE_PROOF_ACTIVE", "1");
            let limits = ProcessLimits {
                timeout,
                max_output_bytes: allowance,
            };
            if let Some(check) = process_check.as_deref_mut() {
                bounded_capture_with_group_grace(
                    &mut command,
                    limits,
                    budget.cancel,
                    Duration::from_millis(200),
                    Some(check),
                )
            } else {
                bounded_capture_with_group_grace(
                    &mut command,
                    limits,
                    budget.cancel,
                    Duration::from_millis(200),
                    None,
                )
            }
        })();
        let next = match next {
            Ok(next) => next,
            Err(cause) => {
                if captured.is_none() {
                    return Err(cause);
                }
                let message = cause.to_string();
                steps.push(StepDiagnostic {
                    index,
                    duration_ms: step_started.elapsed().as_millis(),
                    termination: "PreparationOrSpawnFailed".into(),
                    exit_code: None,
                    stdout_digest: format!("sha256:{:x}", Sha256::digest([])),
                    stderr_digest: format!("sha256:{:x}", Sha256::digest([])),
                    error: Some(message.clone()),
                });
                execution_error = Some(message);
                break;
            }
        };
        let path_error = verify_measured_path(invocation, scratch)
            .err()
            .map(|cause| cause.to_string());
        steps.push(StepDiagnostic {
            index,
            duration_ms: next.duration.as_millis(),
            termination: format!("{:?}", next.termination),
            exit_code: next.output.status.code(),
            stdout_digest: format!("sha256:{:x}", Sha256::digest(&next.output.stdout)),
            stderr_digest: format!("sha256:{:x}", Sha256::digest(&next.output.stderr)),
            error: path_error.clone(),
        });
        let succeeded = next.termination == Termination::Exited
            && next.output.status.success()
            && path_error.is_none();
        if let Some(message) = path_error {
            execution_error.get_or_insert(message);
        }
        if let Some(previous) = &mut captured {
            previous.output.status = next.output.status;
            previous.output.stdout.extend(next.output.stdout);
            previous.output.stderr.extend(next.output.stderr);
            previous.termination = next.termination;
        } else {
            captured = Some(next);
        }
        if !succeeded {
            break;
        }
    }
    let mut captured = captured.ok_or_else(|| invalid("native check executed no commands"))?;
    captured.duration = started.elapsed();
    Ok((captured, steps, execution_error))
}

/// Internal diagnostic seam for an incomplete source slice. It executes the
/// same reviewed commands as the full runner but cannot produce SuiteEvidence
/// or a readiness verdict. The caller owns the TempDir and source recaptures.
pub(crate) struct InvocationCapture {
    pub capture: ProcessCapture,
    pub steps: Vec<StepDiagnostic>,
    pub error: Option<String>,
    pub toolchain_digest: String,
}

pub(crate) fn capture_diagnostic(
    invocation: &Invocation,
    inputs: &IdentityInputs,
    snapshot: &OwnedExecutionSnapshot,
    scratch: &tempfile::TempDir,
    limits: SuiteLimits,
    cancel: &Cancellation,
) -> io::Result<InvocationCapture> {
    if std::env::var_os("DECAPOD_NATIVE_PROOF_ACTIVE").is_some() {
        return Err(invalid(
            "recursive native diagnostic execution is forbidden",
        ));
    }
    if limits.timeout.is_zero() || limits.max_output_bytes < 2 {
        return Err(invalid("invalid native diagnostic budget"));
    }
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("native diagnostic deadline overflow"))?,
        cancel,
        limits.max_hashed_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    let self_digest = budget.hash_file(&std::env::current_exe()?.canonicalize()?)?;
    validate_invocation(invocation, inputs, &mut budget, &self_digest)?;
    let toolchain_digest = measured_toolchain(invocation, &mut budget)?;
    let diagnostic_label = invocation
        .program
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("diagnostic");
    let (capture, steps, mut error) = execute_commands(
        &format!("diagnostic:{diagnostic_label}"),
        invocation,
        snapshot,
        scratch.path(),
        &mut budget,
        limits.max_output_bytes,
        &toolchain_digest,
        &mut None,
    )?;
    match measured_toolchain(invocation, &mut budget) {
        Ok(current) if current == toolchain_digest => {}
        Ok(_) => {
            error.get_or_insert_with(|| {
                "native diagnostic toolchain changed during execution".into()
            });
        }
        Err(cause) => {
            error.get_or_insert_with(|| {
                format!("native diagnostic toolchain recapture failed: {cause}")
            });
        }
    }
    Ok(InvocationCapture {
        capture,
        steps,
        error,
        toolchain_digest,
    })
}
fn purpose(kind: CheckKind) -> Option<ExecutionPurpose> {
    match kind {
        CheckKind::SourceCi | CheckKind::RepositoryLocal => Some(ExecutionPurpose::SourceCheck),
        CheckKind::DerivedRelease => Some(ExecutionPurpose::ReleaseProof),
        CheckKind::CandidateBuild => Some(ExecutionPurpose::CandidateBuild),
        CheckKind::Validator => None,
    }
}

/// Execute only after source-policy review has bound every invocation digest and
/// direct tool digest in `plan`. No receipt, YAML or shell is read as authority.
/// A run is usable only when `failure` is None AND readiness_evidence::verify
/// accepts it against a freshly captured current identity and current facts.
pub fn run_native(
    plan: &ExpectedPlan,
    invocations: &BTreeMap<CheckKey, Invocation>,
    inputs: &IdentityInputs,
    facts: &ApplicabilityFacts,
    limits: SuiteLimits,
    snapshot: &OwnedExecutionSnapshot,
    cancel: &Cancellation,
) -> io::Result<NativeRun> {
    run_native_controlled(
        plan,
        invocations,
        inputs,
        facts,
        limits,
        snapshot,
        NativeRunControl {
            cancel,
            process_check: None,
        },
    )
}

pub(crate) struct NativeRunControl<'a> {
    pub(crate) cancel: &'a Cancellation,
    pub(crate) process_check: Option<ProcessCheck<'a>>,
}

pub(crate) fn run_native_controlled(
    plan: &ExpectedPlan,
    invocations: &BTreeMap<CheckKey, Invocation>,
    inputs: &IdentityInputs,
    facts: &ApplicabilityFacts,
    limits: SuiteLimits,
    snapshot: &OwnedExecutionSnapshot,
    control: NativeRunControl<'_>,
) -> io::Result<NativeRun> {
    let NativeRunControl {
        cancel,
        mut process_check,
    } = control;
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native proof requires a Unix process-group adapter",
        ));
    }
    if std::env::var_os("DECAPOD_NATIVE_PROOF_ACTIVE").is_some() {
        return Err(invalid("recursive native proof execution is forbidden"));
    }
    if plan.checks.is_empty()
        || plan.checks.len() > limits.max_checks
        || limits.timeout.is_zero()
        || limits.max_hashed_bytes == 0
        || limits.max_output_bytes == 0
        || limits.max_output_bytes > 256 * 1024 * 1024
        || limits.git_output_limit == 0
        || limits.git_output_limit > 64 * 1024 * 1024
    {
        return Err(invalid("empty or invalid native suite budget/plan"));
    }
    if inputs.root.canonicalize()? != inputs.root
        || inputs.git_program.canonicalize()? != inputs.git_program
        || inputs.repository.trim().is_empty()
        || !inputs.accepted_base_ref.starts_with("refs/")
        || inputs.accepted_base_ref.contains(['\0', ' ', '\n'])
    {
        return Err(invalid("invalid independently supplied identity inputs"));
    }
    native_executable(&inputs.git_program)?;
    if inputs.git_program.file_name().and_then(|n| n.to_str()) != Some("git") {
        return Err(invalid("material capture requires the reviewed Git tool"));
    }
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("suite deadline overflow"))?,
        cancel,
        limits.max_hashed_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    budget.remaining()?;
    if snapshot.root.starts_with(&inputs.root) || inputs.root.starts_with(&snapshot.root) {
        return Err(invalid(
            "execution snapshot must be separate from source worktree",
        ));
    }
    let before = capture_identity(inputs, invocations, &mut budget)?;
    let snapshot_before = capture_snapshot(snapshot, inputs, &before, &mut budget)?;
    let mut results = Vec::new();
    // Synthesize only non-execution predicate evidence; verifier proves it from
    // the independently supplied current facts before any proof command starts.
    for check in &plan.checks {
        if let Requirement::NotApplicable(predicate) = &check.requirement {
            results.push(CheckResult {
                key: check.key.clone(),
                definition_digest: check.definition_digest.clone(),
                invocation_digest: check.invocation_digest.clone(),
                toolchain_digest: check.toolchain_digest.clone(),
                executor: check.executor,
                identity: before.clone(),
                observation: Observation::NotApplicable {
                    predicate_digest: json_digest(predicate)?,
                },
            });
        }
    }
    let preflight = SuiteEvidence {
        schema_version: evidence::SCHEMA_VERSION.into(),
        expected_plan_digest: plan.digest().map_err(io::Error::other)?,
        before: before.clone(),
        after: before.clone(),
        facts: facts.clone(),
        results: results.clone(),
    };
    let failures: Vec<_> = evidence::verify(plan, &before, facts, &preflight)
        .failures
        .into_iter()
        .filter(|f| !matches!(f, Failure::Missing(_)))
        .collect();
    if !failures.is_empty() {
        return Err(invalid(format!("invalid native plan: {failures:?}")));
    }
    let executing: BTreeSet<_> = plan
        .checks
        .iter()
        .filter(|c| c.requirement == Requirement::Execute)
        .map(|c| c.key.clone())
        .collect();
    if executing.is_empty() || executing != invocations.keys().cloned().collect() {
        return Err(invalid("native invocation inventory mismatch"));
    }
    let self_digest = budget.hash_file(&std::env::current_exe()?.canonicalize()?)?;
    for check in plan
        .checks
        .iter()
        .filter(|c| c.requirement == Requirement::Execute)
    {
        let invocation = &invocations[&check.key];
        if check.executor != Provider::Native
            || purpose(check.kind) != Some(invocation.purpose)
            || check.invocation_digest != invocation.digest()?
            || (invocation.capabilities == ReviewedCapabilities::RepositoryDeclaredLocalCheck
                && check.kind != CheckKind::RepositoryLocal)
        {
            return Err(invalid("unreviewed native invocation/purpose/backend"));
        }
        if let Err(err) = validate_invocation(invocation, inputs, &mut budget, &self_digest) {
            if let Some(incompat) = err
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<IncompatibleNativeExecutableError>())
            {
                return Err(incompatible_executable_error(
                    err.kind(),
                    Some(check.key.job.clone()),
                    incompat.message.clone(),
                ));
            }
            return Err(invalid(format!("{}: {err}", check.key.job)));
        }
        if check.toolchain_digest != measured_toolchain(invocation, &mut budget)? {
            return Err(invalid("reviewed executable digest changed"));
        }
    }
    let mut done: BTreeSet<_> = results.iter().map(|r| r.key.clone()).collect();
    let mut diagnostics = Vec::new();
    let mut remaining_output = limits.max_output_bytes;
    let mut failure = None;
    while done.len() < plan.checks.len() {
        if let Err(error) = budget.remaining() {
            failure = Some(error.to_string());
            break;
        }
        let check = plan
            .checks
            .iter()
            .find(|c| {
                !done.contains(&c.key)
                    && c.dependencies
                        .iter()
                        .all(|d| matches!(d, Dependency::Check(k) if done.contains(k)))
            })
            .ok_or_else(|| invalid("native plan dependency cycle"))?;
        let invocation = &invocations[&check.key];
        // Detect direct tool replacement after preflight; material is recaptured
        // after the suite. Fully race-free execution requires an isolated snapshot.
        let actual_tool_digest = measured_toolchain(invocation, &mut budget)?;
        if actual_tool_digest != check.toolchain_digest {
            failure = Some("tool changed after preflight".into());
            break;
        }
        let scratch = tempfile::Builder::new()
            .prefix("native-proof-")
            .tempdir_in(snapshot.storage.path())?;
        if invocation.capabilities == ReviewedCapabilities::RepositoryDeclaredLocalCheck {
            // The repository host reserves HOME for this owned directory;
            // ambient HOME is not inherited. This is not an OS sandbox.
            fs::create_dir(scratch.path().join("home"))?;
        }
        let execution_id = format!(
            "native:{}:{}",
            std::process::id(),
            scratch.path().file_name().unwrap().to_string_lossy()
        );
        if remaining_output < 2 {
            let _ = scratch.close();
            failure = Some("suite output budget exhausted".into());
            break;
        }
        let captured = execute_commands(
            &check.key.job,
            invocation,
            snapshot,
            scratch.path(),
            &mut budget,
            remaining_output,
            &actual_tool_digest,
            &mut process_check,
        );
        let (captured, steps, execution_error) = match captured {
            Ok(capture) => capture,
            Err(error) => {
                let cleanup = scratch.close();
                failure = Some(format!(
                    "native spawn/capture failed: {error}; cleanup={cleanup:?}"
                ));
                break;
            }
        };
        remaining_output -= captured.output.stdout.len() + captured.output.stderr.len();
        let mut conclusion = match captured.termination {
            Termination::Exited if captured.output.status.success() => Conclusion::Success,
            Termination::Exited | Termination::OutputLimit => Conclusion::Failure,
            Termination::Cancelled => Conclusion::Cancelled,
            Termination::TimedOut => Conclusion::TimedOut,
        };
        let mut error = execution_error;
        if error.is_some() {
            conclusion = Conclusion::Failure;
        }
        let mut artifact_digest = None;
        if conclusion == Conclusion::Success && !invocation.artifacts.is_empty() {
            let mut artifacts = BTreeMap::new();
            for artifact in &invocation.artifacts {
                let measured =
                    contained(scratch.path(), Path::new(artifact), false).and_then(|path| {
                        if fs::symlink_metadata(&path)?.len() == 0 {
                            return Err(invalid("produced artifact is empty"));
                        }
                        budget.hash_file(&path)
                    });
                match measured {
                    Ok(hash) => {
                        artifacts.insert(artifact, hash);
                    }
                    Err(cause) => {
                        error = Some(format!(
                            "required produced artifact missing/invalid: {cause}"
                        ));
                        conclusion = Conclusion::Failure;
                        break;
                    }
                }
            }
            if conclusion == Conclusion::Success {
                artifact_digest = Some(json_digest(&artifacts)?);
            }
        }
        if let Err(cause) = scratch.close() {
            error.get_or_insert_with(|| format!("owned scratch cleanup failed: {cause}"));
            conclusion = Conclusion::Failure;
        }
        let mut output_hash = Sha256::new();
        output_hash.update(b"native-capture-v1\0");
        output_hash.update(format!("{:?}\0", captured.termination));
        for stream in [&captured.output.stdout, &captured.output.stderr] {
            output_hash.update((stream.len() as u64).to_be_bytes());
            output_hash.update(stream);
        }
        if !invocation.following.is_empty() {
            output_hash.update(b"native-sequence-v1\0");
            output_hash.update(serde_json::to_vec(&steps).map_err(io::Error::other)?);
        }
        let output_digest = format!("sha256:{:x}", output_hash.finalize());
        results.push(CheckResult {
            key: check.key.clone(),
            definition_digest: check.definition_digest.clone(),
            invocation_digest: invocation.digest()?,
            toolchain_digest: actual_tool_digest,
            executor: Provider::Native,
            identity: before.clone(),
            observation: Observation::Executed {
                execution_id,
                conclusion,
                exit_code: captured.output.status.code(),
                output_digest,
                artifact_digest,
            },
        });
        diagnostics.push(CheckDiagnostic {
            key: check.key.clone(),
            duration: captured.duration,
            termination: captured.termination,
            stdout: captured.output.stdout,
            stderr: captured.output.stderr,
            error,
            steps,
        });
        done.insert(check.key.clone());
        if conclusion != Conclusion::Success {
            failure = Some(format!("native check did not succeed: {:?}", check.key));
            break;
        }
    }
    match capture_snapshot(snapshot, inputs, &before, &mut budget) {
        Ok(snapshot_after) if snapshot_after == snapshot_before => {}
        Ok(_) => {
            failure.get_or_insert_with(|| "execution snapshot changed during suite".into());
        }
        Err(error) => {
            failure.get_or_insert_with(|| format!("execution snapshot recapture failed: {error}"));
        }
    }
    // Never copy 'before' into 'after' as evidence of recapture. If recapture is
    // impossible, use an invalid sentinel so even consumers ignoring failure
    // cannot accidentally turn this incomplete run into readiness.
    let after = match capture_identity(inputs, invocations, &mut budget) {
        Ok(after) => after,
        Err(error) => {
            failure.get_or_insert_with(|| format!("post-run identity capture failed: {error}"));
            let mut invalid = before.clone();
            invalid.tree_digest.clear();
            invalid
        }
    };
    if before != after {
        failure.get_or_insert_with(|| "material changed during native suite".into());
    }
    // Snapshot/custody/cleanup failure must remain NotReady even if a caller
    // accidentally drops the diagnostic envelope and invokes the pure verifier.
    if let Some(cause) = &failure {
        if let Some(CheckResult {
            observation: Observation::Executed { conclusion, .. },
            ..
        }) = results
            .iter_mut()
            .rev()
            .find(|r| matches!(r.observation, Observation::Executed { .. }))
            && *conclusion == Conclusion::Success
        {
            *conclusion = Conclusion::Failure;
        }
        if let Some(diagnostic) = diagnostics.last_mut() {
            diagnostic.error.get_or_insert_with(|| cause.clone());
        }
    }
    Ok(NativeRun {
        evidence: SuiteEvidence {
            after,
            results,
            ..preflight
        },
        diagnostics,
        failure,
    })
}

/// Fresh independently measured identity for the final verification boundary.
/// Input inventories/profile trust has the same contract as run_native.
pub fn capture_current_identity(
    inputs: &IdentityInputs,
    invocations: &BTreeMap<CheckKey, Invocation>,
    limits: SuiteLimits,
    cancel: &Cancellation,
) -> io::Result<MaterialIdentity> {
    native_executable(&inputs.git_program)?;
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("suite deadline overflow"))?,
        cancel,
        limits.max_hashed_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    capture_identity(inputs, invocations, &mut budget)
}

/// Reconstruct a canonical producer record's applicability without running a check.
/// Callers must obtain these references from the canonical observed-proof owner,
/// never from an agent-supplied receipt or command declaration.
pub(crate) fn capture_readonly_identity(
    inputs: &IdentityInputs,
    toolchains: &[(CheckKey, ToolchainInputs)],
    limits: SuiteLimits,
    cancel: &Cancellation,
) -> io::Result<MaterialIdentity> {
    if toolchains.len() > limits.max_checks {
        return Err(invalid("read-only toolchain inventory exceeds check bound"));
    }
    native_executable(&inputs.git_program)?;
    let mut budget = Budget::new(
        Instant::now()
            .checked_add(limits.timeout)
            .ok_or_else(|| invalid("suite deadline overflow"))?,
        cancel,
        limits.max_hashed_bytes,
        inputs.git_program.clone(),
        limits.git_output_limit,
    );
    capture_identity_with_toolchains(inputs, &mut budget, |budget| {
        measure_readonly_toolchains(toolchains, budget)
    })
}

fn measure_readonly_toolchains(
    toolchains: &[(CheckKey, ToolchainInputs)],
    budget: &mut Budget<'_>,
) -> io::Result<BTreeMap<CheckKey, String>> {
    let mut measured = BTreeMap::new();
    // Shared paths describe a single observation within this capture. Execution
    // checks and subsequent captures each measure the live files again.
    let mut files = BTreeMap::<PathBuf, String>::new();
    for (key, tools) in toolchains {
        if tools.files.len() > 4096 || tools.following_programs.len() > 1024 {
            return Err(invalid("read-only toolchain inventory exceeds file bound"));
        }
        for path in std::iter::once(&tools.program).chain(tools.following_programs.iter()) {
            if !path.is_absolute() || path.canonicalize()? != *path {
                return Err(invalid("read-only program identity is not canonical"));
            }
            native_executable(path)?;
        }
        let digest = measured_toolchain_inputs(tools, |path| {
            budget.remaining()?;
            if let Some(digest) = files.get(path) {
                return Ok(digest.clone());
            }
            let digest = budget.hash_file(path)?;
            files.insert(path.to_path_buf(), digest.clone());
            Ok(digest)
        })?;
        if measured.insert(key.clone(), digest).is_some() {
            return Err(invalid("duplicate read-only toolchain check"));
        }
    }
    Ok(measured)
}

fn capture_snapshot(
    snapshot: &OwnedExecutionSnapshot,
    inputs: &IdentityInputs,
    source: &MaterialIdentity,
    budget: &mut Budget<'_>,
) -> io::Result<String> {
    let actual_root = PathBuf::from(text(
        budget.git(&snapshot.root, &["rev-parse", "--show-toplevel"])?,
    )?);
    if actual_root.canonicalize()? != snapshot.root {
        return Err(invalid(
            "snapshot Git worktree resolves outside the owned checkout",
        ));
    }
    let captured =
        material::capture_detached_with_io(&snapshot.root, &inputs.declared_untracked, budget)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        for (path, entry) in &captured.files {
            budget.remaining()?;
            if matches!(entry.mode.as_str(), "100644" | "100755")
                && fs::symlink_metadata(snapshot.root.join(path))?.nlink() != 1
            {
                return Err(invalid(
                    "execution material must not be hardlinked to another checkout",
                ));
            }
        }
    }
    if tag_refs(&inputs.root, budget)? != tag_refs(&snapshot.root, budget)? {
        return Err(invalid(
            "snapshot tag inventory differs from original source",
        ));
    }
    let mut snapshot_inputs = inputs.clone();
    snapshot_inputs.root = snapshot.root.clone();
    if filtered_index(inputs, budget)? != filtered_index(&snapshot_inputs, budget)? {
        return Err(invalid(
            "snapshot staging does not match original source index",
        ));
    }
    let content = captured.content_digest().map_err(io::Error::other)?;
    if captured.head_revision != source.head_revision || content != source.tree_digest {
        return Err(invalid(
            "execution snapshot does not match source HEAD and material",
        ));
    }
    Ok(content)
}

/// Bounded, source-preserving creation of owned native execution snapshots.
pub mod snapshot;

fn filtered_index(inputs: &IdentityInputs, budget: &mut Budget<'_>) -> io::Result<Vec<String>> {
    let bytes = budget.git(&inputs.root, &["ls-files", "--stage", "-z"])?;
    let mut records = Vec::new();
    for record in bytes.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let record = std::str::from_utf8(record).map_err(|_| invalid("non-UTF-8 index input"))?;
        let (_, path) = record
            .split_once('\t')
            .ok_or_else(|| invalid("malformed index record"))?;
        if !material::is_bookkeeping(path) {
            records.push(record.to_owned());
        }
    }
    records.sort();
    Ok(records)
}

fn tag_refs(root: &Path, budget: &mut Budget<'_>) -> io::Result<BTreeMap<String, String>> {
    let bytes = budget.git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/tags/",
        ],
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid("non-UTF-8 tag ref"))?;
    let mut tags = BTreeMap::new();
    for line in text.lines() {
        let (name, oid) = line
            .split_once(' ')
            .ok_or_else(|| invalid("invalid tag ref"))?;
        if !name.starts_with("refs/tags/") || tags.insert(name.into(), oid.into()).is_some() {
            return Err(invalid("invalid/duplicate tag ref inventory"));
        }
    }
    Ok(tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_tool(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        // native_executable requires an absolute canonical path.
        let path = dir.path().canonicalize().unwrap().join(name);
        std::fs::write(&path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    fn macho_arm64() -> Vec<u8> {
        let mut v = vec![0xcf, 0xfa, 0xed, 0xfe];
        v.extend_from_slice(&0x0100_000C_u32.to_le_bytes());
        v.extend_from_slice(&[0; 16]);
        v
    }

    fn elf_x86_64() -> Vec<u8> {
        let mut v = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0];
        v.extend_from_slice(&[0; 8]);
        v.extend_from_slice(&2_u16.to_le_bytes()); // e_type = ET_EXEC
        v.extend_from_slice(&0x3E_u16.to_le_bytes()); // e_machine = EM_X86_64
        v
    }

    #[test]
    fn readonly_identity_reuses_shared_tool_bytes_within_one_capture() {
        let dir = tempfile::tempdir().unwrap();
        let mut executable_header = [0; 32];
        fs::File::open(std::env::current_exe().unwrap())
            .unwrap()
            .read_exact(&mut executable_header)
            .unwrap();
        let program = write_tool(&dir, "program", &executable_header);
        let dependency = write_tool(&dir, "dependency", b"first");
        let check = |job: &str| CheckKey {
            provider: Provider::Native,
            workflow: "native".into(),
            job: job.into(),
            matrix: BTreeMap::new(),
            profile: "proof".into(),
        };
        let build = ToolchainInputs {
            program: program.clone(),
            files: BTreeMap::from([("dependency".into(), dependency.clone())]),
            following_programs: vec![program.clone()],
        };
        let verify = ToolchainInputs {
            following_programs: Vec::new(),
            ..build.clone()
        };
        let cancel = Cancellation::default();
        let budget = |max_bytes| {
            Budget::new(
                Instant::now() + Duration::from_secs(10),
                &cancel,
                max_bytes,
                PathBuf::new(),
                1,
            )
        };
        let bindings = vec![(check("build"), build), (check("verify"), verify)];
        let measured = measure_readonly_toolchains(&bindings, &mut budget(37)).unwrap();
        for (key, tools) in &bindings {
            let mut independent = budget(128);
            assert_eq!(
                measured[key],
                measured_toolchain_inputs(tools, |path| independent.hash_file(path)).unwrap()
            );
        }
        assert_ne!(measured[&check("build")], measured[&check("verify")]);
        assert!(measure_readonly_toolchains(&bindings, &mut budget(36)).is_err());

        fs::write(dependency, b"other").unwrap();
        let changed = measure_readonly_toolchains(&bindings, &mut budget(37)).unwrap();
        assert_ne!(measured[&check("build")], changed[&check("build")]);
        assert_ne!(measured[&check("verify")], changed[&check("verify")]);
    }

    #[test]
    fn describe_mach_o_arm64() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_tool(&dir, "alejandra", &macho_arm64());
        assert_eq!(describe_executable(&path).unwrap(), "Mach-O arm64");
    }

    #[test]
    fn describe_elf_x86_64() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_tool(&dir, "tool", &elf_x86_64());
        assert_eq!(describe_executable(&path).unwrap(), "ELF x86_64 (64-bit)");
    }

    #[test]
    fn describe_script_and_fat_binary() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_tool(&dir, "run.sh", b"#!/bin/sh\necho hi\n");
        assert_eq!(describe_executable(&script).unwrap(), "script");
        let mut fat = vec![0xca, 0xfe, 0xba, 0xbe];
        fat.extend_from_slice(&1_u32.to_be_bytes()); // nfat_arch
        fat.extend_from_slice(&0x0100_000C_u32.to_be_bytes()); // first arch arm64
        let fat_path = write_tool(&dir, "fat", &fat);
        assert_eq!(
            describe_executable(&fat_path).unwrap(),
            "Mach-O fat binary (first arch arm64)"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_rejects_foreign_mach_o_with_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_tool(&dir, "alejandra", &macho_arm64());
        let err = native_executable(&path).unwrap_err();
        assert!(
            err.get_ref()
                .and_then(|cause| cause.downcast_ref::<IncompatibleNativeExecutableError>())
                .is_some()
        );
        assert_eq!(
            err.to_string(),
            format!(
                "{} is Mach-O arm64; native Linux validation requires {}",
                path.display(),
                native_expected_tool().unwrap()
            )
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_accepts_elf_tool() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_tool(&dir, "tool", &elf_x86_64());
        native_executable(&path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_rejects_foreign_elf_with_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_tool(&dir, "alejandra", &elf_x86_64());
        let err = native_executable(&path).unwrap_err();
        assert!(
            err.get_ref()
                .and_then(|cause| cause.downcast_ref::<IncompatibleNativeExecutableError>())
                .is_some()
        );
        assert_eq!(
            err.to_string(),
            format!(
                "{} is ELF x86_64 (64-bit); native macOS validation requires {}",
                path.display(),
                native_expected_tool().unwrap()
            )
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn capture_diagnostic_materializes_and_verifies_measured_path() {
        use std::os::unix::fs::symlink;

        let program = ["/usr/bin/python3", "/usr/local/bin/python3"]
            .into_iter()
            .find_map(|path| Path::new(path).canonicalize().ok())
            .expect("native diagnostic regression requires installed Python 3");
        let git_program = Path::new("/usr/bin/git").canonicalize().unwrap();
        let helper = program
            .file_name()
            .and_then(|name| name.to_str())
            .expect("reviewed executable must have UTF-8 basename")
            .to_owned();

        let shared_bin = tempfile::tempdir().unwrap();
        symlink(&program, shared_bin.path().join(&helper)).unwrap();
        symlink("/bin/sh", shared_bin.path().join("unrelated")).unwrap();

        let source_dir = tempfile::tempdir().unwrap();
        let source_root = source_dir.path().canonicalize().unwrap();
        let canonical_tmp = std::env::temp_dir().canonicalize().unwrap();
        let snapshot_storage = tempfile::tempdir_in(&canonical_tmp).unwrap();
        fs::create_dir_all(snapshot_storage.path().join("tree/.git")).unwrap();
        let snapshot =
            OwnedExecutionSnapshot::prepared(snapshot_storage, Path::new("tree")).unwrap();

        let inputs = IdentityInputs {
            root: source_root,
            git_program,
            repository: "fixture/measured-path".into(),
            base_branch: "main".into(),
            accepted_base_ref: "refs/remotes/origin/main".into(),
            declared_untracked: BTreeSet::new(),
            configuration: BTreeSet::new(),
            workflows: BTreeSet::new(),
            candidate_inputs: BTreeSet::new(),
        };
        let make_invocation = |script: String| Invocation {
            platform: NativePlatform::current().unwrap(),
            program: program.clone(),
            toolchain_files: BTreeMap::new(),
            arguments: vec![
                Value::Literal("-I".into()),
                Value::Literal("-S".into()),
                Value::Literal("-B".into()),
                Value::Literal("-c".into()),
                Value::Literal(script),
            ],
            directory: PathBuf::from("."),
            environment: BTreeMap::from([
                ("HOME".into(), Value::ScratchPath("home".into())),
                (
                    "PATH".into(),
                    Value::MeasuredPath {
                        directories: shared_bin
                            .path()
                            .canonicalize()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                        links: BTreeMap::from([(helper.clone(), program.clone())]),
                    },
                ),
            ]),
            purpose: ExecutionPurpose::SourceCheck,
            capabilities: ReviewedCapabilities::RepositoryDeclaredLocalCheck,
            timeout_ms: 10_000,
            output_limit: 1024 * 1024,
            artifacts: BTreeSet::new(),
            following: Vec::new(),
        };
        let limits = SuiteLimits {
            timeout: Duration::from_secs(30),
            max_checks: 16,
            max_hashed_bytes: 2 * 1024 * 1024 * 1024,
            max_output_bytes: 1024 * 1024,
            git_output_limit: 1024 * 1024,
        };
        let cancel = Cancellation::default();

        let run_case = |script: String| {
            let scratch = tempfile::tempdir().unwrap();
            fs::create_dir(scratch.path().join("home")).unwrap();
            let invocation = make_invocation(script);
            capture_diagnostic(&invocation, &inputs, &snapshot, &scratch, limits, &cancel).unwrap()
        };

        // 1. Approved measured helper is present by its real basename; unrelated sibling stays absent.
        let ok = run_case(format!(
            r#"
import os, shutil, subprocess
assert os.listdir(os.environ["PATH"]) == [{helper:?}]
assert shutil.which("unrelated") is None
assert subprocess.check_output([{helper:?}, "-I", "-S", "-B", "-c", "print(42)"]).strip() == b"42"
"#
        ));
        assert_eq!(ok.capture.termination, Termination::Exited);
        assert!(
            ok.capture.output.status.success(),
            "{:?}",
            ok.capture.output
        );
        assert!(ok.error.is_none(), "{:?}", ok.error);
        assert_eq!(ok.steps.len(), 1);
        assert!(ok.steps[0].error.is_none());

        // 2. Removing the approved link and exiting 0 still yields a failed diagnostic.
        let removed = run_case(format!(
            r#"
import os
os.unlink(os.path.join(os.environ["PATH"], {helper:?}))
"#
        ));
        assert_eq!(removed.capture.termination, Termination::Exited);
        assert_eq!(removed.capture.output.status.code(), Some(0));
        assert_eq!(removed.error.as_deref(), Some("measured PATH link missing"));
        assert_eq!(
            removed.steps[0].error.as_deref(),
            Some("measured PATH link missing")
        );

        // 3. Retargeting the approved link and exiting 0 yields a failed diagnostic.
        let retargeted = run_case(format!(
            r#"
import os
link = os.path.join(os.environ["PATH"], {helper:?})
os.unlink(link)
os.symlink("/bin/sh", link)
"#
        ));
        assert_eq!(retargeted.capture.termination, Termination::Exited);
        assert_eq!(retargeted.capture.output.status.code(), Some(0));
        assert_eq!(
            retargeted.error.as_deref(),
            Some("measured PATH link changed")
        );
        assert_eq!(
            retargeted.steps[0].error.as_deref(),
            Some("measured PATH link changed")
        );
        assert!(shared_bin.path().join(&helper).exists());
    }

    #[test]
    fn git_query_classification_and_budget_cap_2817() {
        for metadata_args in [
            &["rev-parse", "--verify", "HEAD"][..],
            &["ls-tree", "-rz", "--full-tree", "HEAD"][..],
            &["diff-tree", "--no-commit-id", "HEAD"][..],
            &["ls-files", "--stage", "-z"][..],
            &["for-each-ref", "refs/tags/"][..],
            &["cat-file", "blob", "deadbeef"][..],
            &["show", "HEAD:.decapod/config.toml"][..],
            &["config", "--null", "--get-regexp", "remote"][..],
            &["remote"][..],
        ] {
            assert_eq!(
                classify_git_query(metadata_args),
                GitQueryClass::Metadata,
                "args={metadata_args:?}"
            );
            assert_eq!(
                git_query_timeout_cap(metadata_args, Duration::from_secs(15)),
                Duration::from_secs(15)
            );
            assert_eq!(
                git_query_timeout_cap(metadata_args, Duration::from_secs(120)),
                METADATA_GIT_QUERY_TIMEOUT
            );
            assert_eq!(
                git_query_timeout_cap(metadata_args, Duration::from_secs(600)),
                METADATA_GIT_QUERY_TIMEOUT
            );
        }

        for materialization_args in [
            &["bundle", "create", "--version=2", "/tmp/a.bundle", "HEAD"][..],
            &["bundle", "unbundle", "/tmp/a.bundle"][..],
            &["bundle", "verify", "/tmp/a.bundle"][..],
            &["archive", "--format=tar", "HEAD"][..],
            &["checkout", "--detach", "HEAD"][..],
            &["read-tree", "HEAD"][..],
            &["hash-object", "-w", "/tmp/blob"][..],
            &["index-pack", "/tmp/a.pack"][..],
            &["pack-objects", "--stdout"][..],
            &["unpack-objects"][..],
        ] {
            assert_eq!(
                classify_git_query(materialization_args),
                GitQueryClass::Materialization,
                "args={materialization_args:?}"
            );
            // Outer remaining budget always remains the hard upper bound.
            assert_eq!(
                git_query_timeout_cap(materialization_args, Duration::from_secs(15)),
                Duration::from_secs(15)
            );
            // Remaining budget between 60s and 300s is granted in full for heavy materialization.
            assert_eq!(
                git_query_timeout_cap(materialization_args, Duration::from_secs(180)),
                Duration::from_secs(180)
            );
            // Never exceeds the bounded 300s materialization ceiling.
            assert_eq!(
                git_query_timeout_cap(materialization_args, Duration::from_secs(900)),
                MATERIALIZATION_GIT_QUERY_TIMEOUT
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn bounded_git_query_timeout_surfaces_subcommand_elapsed_and_cap_2817() {
        let dir = tempfile::tempdir().unwrap();
        let slow_git = write_tool(&dir, "git", b"#!/bin/sh\nsleep 0.35\nprintf 'ok'\nexit 0\n");
        let cancel = Cancellation::default();

        // 1. Metadata query hits its tighter bounded cap (120ms) and emits rich diagnostics.
        let mut metadata_budget = Budget::new(
            Instant::now() + Duration::from_secs(4),
            &cancel,
            1024 * 1024,
            slow_git.clone(),
            64 * 1024,
        )
        .with_git_timeouts(Duration::from_millis(120), Duration::from_millis(1500));
        let err = metadata_budget
            .git_accepted(dir.path(), &["rev-parse", "--verify", "HEAD"], None, &[0])
            .unwrap_err();
        let msg = err.to_string();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "msg={msg}");
        assert!(
            msg.contains("bounded material Git query failed: TimedOut"),
            "msg={msg}"
        );
        assert!(msg.contains("subcommand='rev-parse --verify'"), "msg={msg}");
        assert!(msg.contains("class=metadata"), "msg={msg}");
        assert!(msg.contains("elapsed_ms="), "msg={msg}");
        assert!(msg.contains("timeout_ms=120"), "msg={msg}");

        // 2. Heavy materialization query uses the larger bounded cap (1500ms > 350ms) and succeeds.
        let mut heavy_budget = Budget::new(
            Instant::now() + Duration::from_secs(4),
            &cancel,
            1024 * 1024,
            slow_git.clone(),
            64 * 1024,
        )
        .with_git_timeouts(Duration::from_millis(120), Duration::from_millis(1500));
        let out = heavy_budget
            .git_accepted(
                dir.path(),
                &["bundle", "create", "--version=2", "/tmp/x", "HEAD"],
                None,
                &[0],
            )
            .unwrap();
        assert_eq!(out, b"ok");

        // 3. Hard outer remaining budget ALWAYS clamps heavy materialization (120ms < 1500ms).
        let mut clamped_budget = Budget::new(
            Instant::now() + Duration::from_millis(120),
            &cancel,
            1024 * 1024,
            slow_git.clone(),
            64 * 1024,
        )
        .with_git_timeouts(Duration::from_millis(120), Duration::from_millis(1500));
        let err = clamped_budget
            .git_accepted(dir.path(), &["bundle", "unbundle", "/tmp/x"], None, &[0])
            .unwrap_err();
        let msg = err.to_string();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "msg={msg}");
        assert!(
            msg.contains("bounded material Git query failed: TimedOut"),
            "msg={msg}"
        );
        assert!(msg.contains("subcommand='bundle unbundle'"), "msg={msg}");
        assert!(msg.contains("class=materialization"), "msg={msg}");
        assert!(msg.contains("elapsed_ms="), "msg={msg}");
        assert!(msg.contains("timeout_ms="), "msg={msg}");

        // 4. Streaming Git query timeout surfaces exact subcommand, class, elapsed_ms, and timeout_ms.
        let mut stream_budget = Budget::new(
            Instant::now() + Duration::from_secs(4),
            &cancel,
            1024 * 1024,
            slow_git,
            64 * 1024,
        )
        .with_git_timeouts(Duration::from_millis(120), Duration::from_millis(1500));
        let err = stream_budget
            .git_stream_stdout(
                dir.path(),
                &["cat-file", "blob", "deadbeef"],
                "stream budget exceeded",
                &mut |_| Ok(()),
            )
            .unwrap_err();
        let msg = err.to_string();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut, "msg={msg}");
        assert!(msg.contains("subcommand='cat-file blob'"), "msg={msg}");
        assert!(msg.contains("class=metadata"), "msg={msg}");
        assert!(msg.contains("elapsed_ms="), "msg={msg}");
        assert!(msg.contains("timeout_ms=120"), "msg={msg}");

        // 5. Non-zero exit surfaces exact subcommand, exit code, elapsed_ms, and timeout_ms.
        let fail_git = write_tool(&dir, "git-fail", b"#!/bin/sh\nexit 128\n");
        let mut fail_budget = Budget::new(
            Instant::now() + Duration::from_secs(4),
            &cancel,
            1024 * 1024,
            fail_git,
            64 * 1024,
        )
        .with_git_timeouts(Duration::from_millis(500), Duration::from_millis(1500));
        let err = fail_budget
            .git_accepted(dir.path(), &["ls-tree", "-rz", "HEAD"], None, &[0])
            .unwrap_err();
        let msg = err.to_string();
        assert_eq!(err.kind(), io::ErrorKind::Other, "msg={msg}");
        assert!(
            msg.contains("bounded material Git query failed: Exited"),
            "msg={msg}"
        );
        assert!(msg.contains("subcommand='ls-tree -rz'"), "msg={msg}");
        assert!(msg.contains("class=metadata"), "msg={msg}");
        assert!(msg.contains("exit=Some(128)"), "msg={msg}");
        assert!(msg.contains("elapsed_ms="), "msg={msg}");
        assert!(msg.contains("timeout_ms=500"), "msg={msg}");
    }
}
