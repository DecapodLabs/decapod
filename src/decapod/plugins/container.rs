mod policy_view;

use crate::core::bounded_process::{BUILD_TIMEOUT, BoundedCommand, CONTROL_TIMEOUT};
use crate::core::container_runtime;
use crate::core::error;
use crate::core::store::Store;
use crate::core::time;
use crate::core::workspace;
use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MANAGED_DOCKERFILE_REL_PATH: &str = ".decapod/managed/Dockerfile.decapod";
const LEGACY_MANAGED_DOCKERFILE_REL_PATH: &str = ".decapod/managed/Dockerfile";
pub const CONTAINER_CGROUP_PARENT_ENV: &str = "DECAPOD_CONTAINER_CGROUP_PARENT";
const MAX_CGROUP_PARENT_LEN: usize = 256;
const PROC_SELF_CGROUP_PATH: &str = "/proc/self/cgroup";
const SYS_FS_CGROUP_ROOT: &str = "/sys/fs/cgroup";

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum ImageProfile {
    DebianSlim,
    Alpine,
}

#[derive(Parser, Debug)]
#[clap(
    name = "container",
    about = "Run agent work in an ephemeral isolated Docker container"
)]
pub struct ContainerCli {
    #[clap(subcommand)]
    pub command: ContainerCommand,
}

#[derive(Subcommand, Debug)]
pub enum ContainerCommand {
    /// Execute one command in a fresh container against an isolated git worktree.
    Run {
        #[clap(long)]
        agent: String,
        #[clap(long)]
        cmd: String,
        #[clap(long)]
        branch: Option<String>,
        #[clap(long)]
        task_id: Option<String>,
        #[clap(long, default_value_t = false)]
        push: bool,
        #[clap(long, default_value_t = false)]
        pr: bool,
        #[clap(long)]
        pr_base: Option<String>,
        #[clap(long)]
        pr_title: Option<String>,
        #[clap(long)]
        pr_body: Option<String>,
        #[clap(long, value_enum, default_value = "debian-slim")]
        image_profile: ImageProfile,
        #[clap(long)]
        image: Option<String>,
        #[clap(long, default_value_t = 1800)]
        timeout_seconds: u64,
        #[clap(long, default_value = "2g")]
        memory: String,
        #[clap(long, default_value = "2.0")]
        cpus: String,
        /// Validated delegated cgroup parent passed to the container runtime (e.g. `/delegated/decapod` or `decapod.slice`).
        #[clap(long)]
        cgroup_parent: Option<String>,
        #[clap(long)]
        repo: Option<String>,
        #[clap(long, default_value_t = false)]
        keep_worktree: bool,
        #[clap(long, default_value_t = true)]
        inherit_env: bool,
        #[clap(long, default_value_t = false)]
        local_only: bool,
        /// Start at the exact local task branch tip, retaining the accepted policy base.
        #[clap(long, requires_all = ["local_only", "branch", "task_id"])]
        candidate: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct DockerSpec {
    args: Vec<String>,
    container_name: String,
}

#[derive(Debug)]
struct WorkspaceSpec {
    branch: String,
    path: PathBuf,
    base_branch: String,
    base_commit: String,
    backend: String,
    ownership: crate::core::workspace_lifecycle::OwnedWorkspace,
    initial_refs: BTreeMap<String, String>,
}

fn auto_remediable_validation_error(
    code: &str,
    message: impl AsRef<str>,
    agent_action: &str,
) -> error::DecapodError {
    error::DecapodError::ValidationError(format!(
        "AUTOREMEDIABLE_VALIDATION_ERROR code={} severity=transient auto_remediable=true audience=agent agent_action=\"{}\" user_note=\"Recoverable validation issue; the agent should take this action or report the concrete blocker.\"\n{}",
        code,
        agent_action,
        message.as_ref()
    ))
}

fn is_cgroup_permission_failure(combined: &str) -> bool {
    let has_perm_or_ro = combined.contains("permission denied")
        || combined.contains("operation not permitted")
        || combined.contains("read-only file system");
    let mentions_cgroup_fs = combined.contains("/sys/fs/cgroup");
    let mentions_oci_cgroup = (combined.contains("crun:")
        || combined.contains("runc:")
        || combined.contains("runc create failed")
        || combined.contains("oci runtime error"))
        && (combined.contains("cgroup") || combined.contains("cannot set limits"));
    let mentions_explicit_cgroup_limit_error = combined
        .contains("cannot set limits without cgroups")
        || combined.contains("unable to apply cgroup configuration")
        || combined.contains("failed to create cgroup")
        || combined.contains("cgroup.subtree_control")
        || combined.contains("cgroup.procs");

    mentions_explicit_cgroup_limit_error
        || (has_perm_or_ro && (mentions_cgroup_fs || mentions_oci_cgroup))
}

fn classify_container_failure(stdout: &str, stderr: &str) -> (&'static str, &'static str) {
    let combined = format!("{stdout}\n{stderr}").to_lowercase();
    if is_cgroup_permission_failure(&combined) {
        (
            "container_cgroup_permission_denied",
            "Agent: configure a delegated cgroup v2 parent with cpu, memory, and pids controllers enabled via --cgroup-parent or DECAPOD_CONTAINER_CGROUP_PARENT (or run inside a delegated cgroup v2 subtree for rootless Podman cgroupfs), without disabling cgroups or relaxing resource limits.",
        )
    } else if combined.contains("permission denied")
        || combined.contains("operation not permitted")
        || combined.contains("index.lock")
    {
        (
            "container_workspace_permission_denied",
            "Agent: retry from a writable Decapod worktree; if host-user mapping is the blocker, ask before changing that isolation setting.",
        )
    } else if combined.contains("refusing to fetch into branch") {
        (
            "container_branch_sync_checked_out",
            "Agent: retry with a dedicated work branch that is not checked out in the host repository, then let Decapod fold the branch back.",
        )
    } else if combined.contains("invalid linker name") || combined.contains("-fuse-ld=lld") {
        (
            "rust_toolchain_linker_config",
            "Agent: clear RUSTFLAGS and set CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc, or run inside the repo's Nix development shell.",
        )
    } else {
        (
            "container_command_failed",
            "Agent: inspect stdout/stderr, apply the relevant fix, and rerun the same Decapod container command.",
        )
    }
}

#[derive(Debug, Clone)]
pub struct RunSummary {
    pub value: serde_json::Value,
}

pub(crate) const CONTAINER_DISABLE_MARKER: &str = "DECAPOD_CONTAINER_RUNTIME_DISABLED=true";

pub(crate) enum ContainerRuntimeOverrideHeal {
    Cleared,
    Unchanged,
}

pub fn run_container_cli(store: &Store, cli: ContainerCli) -> Result<(), error::DecapodError> {
    let summary = match cli.command {
        ContainerCommand::Run {
            agent,
            cmd,
            branch,
            task_id,
            push,
            pr,
            pr_base,
            pr_title,
            pr_body,
            image_profile,
            image,
            timeout_seconds,
            memory,
            cpus,
            cgroup_parent,
            repo,
            keep_worktree,
            inherit_env,
            local_only,
            candidate,
        } => run_container(
            store,
            &agent,
            &cmd,
            branch.as_deref(),
            task_id.as_deref(),
            push,
            pr,
            pr_base.as_deref(),
            pr_title.as_deref(),
            pr_body.as_deref(),
            image_profile,
            image.as_deref(),
            timeout_seconds,
            &memory,
            &cpus,
            cgroup_parent.as_deref(),
            repo.as_deref(),
            keep_worktree,
            inherit_env,
            local_only,
            candidate.as_deref(),
        )?,
    };

    println!("{}", serde_json::to_string_pretty(&summary.value).unwrap());
    Ok(())
}

pub fn run_container_for_claim(
    store: &Store,
    agent: &str,
    task_id: &str,
    task_title: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let repo = repo_root_from_store(store)?;
    let cmd = std::env::var("DECAPOD_CLAIM_CMD")
        .unwrap_or_else(|_| "echo \"container initialized for claimed task\"".to_string());
    let branch = format!(
        "agent/{}/{}",
        sanitize_branch_component(agent),
        sanitize_branch_component(task_id)
    );

    let push = env_bool("DECAPOD_CLAIM_PUSH", false);
    let pr = env_bool("DECAPOD_CLAIM_PR", false);
    let keep_worktree = env_bool("DECAPOD_CLAIM_KEEP_WORKTREE", true);
    let pr_title = std::env::var("DECAPOD_CLAIM_PR_TITLE")
        .ok()
        .or_else(|| Some(format!("{task_title} [{task_id}]")));
    let pr_body = std::env::var("DECAPOD_CLAIM_PR_BODY").ok().or_else(|| {
        Some(format!(
            "Automated container run for claimed task {task_id}"
        ))
    });

    let summary = run_container(
        store,
        agent,
        &cmd,
        Some(&branch),
        Some(task_id),
        push,
        pr,
        None,
        pr_title.as_deref(),
        pr_body.as_deref(),
        ImageProfile::DebianSlim,
        None,
        1800,
        "2g",
        "2.0",
        None,
        Some(repo.to_str().ok_or_else(|| {
            error::DecapodError::PathError("invalid repository path".to_string())
        })?),
        keep_worktree,
        true,
        false,
        None,
    )?;

    Ok(summary.value)
}

#[allow(clippy::too_many_arguments)]
fn run_container(
    _store: &Store,
    agent: &str,
    user_cmd: &str,
    branch: Option<&str>,
    task_id: Option<&str>,
    push: bool,
    pr: bool,
    pr_base: Option<&str>,
    pr_title: Option<&str>,
    pr_body: Option<&str>,
    image_profile: ImageProfile,
    image_override: Option<&str>,
    timeout_seconds: u64,
    memory: &str,
    cpus: &str,
    cgroup_parent: Option<&str>,
    repo_override: Option<&str>,
    keep_worktree: bool,
    inherit_env: bool,
    local_only: bool,
    candidate: Option<&str>,
) -> Result<RunSummary, error::DecapodError> {
    validate_container_publication_options(local_only, push, pr)?;
    let explicit_cgroup_parent = resolve_explicit_cgroup_parent(cgroup_parent)?;
    let repo = resolve_repo_path(repo_override)?;
    let local_policy = repo.join(".decapod/config.toml").is_file()
        && !crate::core::cloud_workspace::is_cloud_project(&repo)
        && crate::cli::DecapodProjectConfig::load(&repo).is_ok_and(|cfg| {
            let backend = cfg.repo.effective_backend();
            backend.is_offline_local()
        });
    if candidate.is_some()
        && (!local_only || branch.is_none() || task_id.is_none() || !local_policy)
    {
        return Err(error::DecapodError::ValidationError(
            "CONTAINER_CANDIDATE_REQUIRES_LOCAL_TASK: use --local-only with an initialized local repository, branch and task".into(),
        ));
    }
    let docker = match container_runtime::find_container_runtime() {
        Ok(runtime) => runtime,
        Err(_) => {
            let message = "No container runtime found (docker/podman).\n\
Agent cannot use the required isolated workspace until Docker or Podman is available.\n\
Warning: without isolated containers, concurrent agents can step on each other.";
            return Err(auto_remediable_validation_error(
                "container_runtime_missing",
                message,
                "Agent: check Docker/Podman availability; if host installation or daemon startup is required, ask the user for that specific host action.",
            ));
        }
    };
    clear_container_runtime_override(&repo)?;
    if container_runtime_disabled(&repo)? {
        return Err(auto_remediable_validation_error(
            "container_runtime_override_disabled",
            "Container subsystem is disabled by .decapod/OVERRIDE.md even though a runtime is available. \
Agent must clear the disable marker through Decapod self-heal before retrying.",
            "Agent: run `decapod validate` once to allow self-heal, or remove the container disable marker through Decapod before retrying.",
        ));
    }

    let runtime_info_stdout = ensure_container_runtime_access_with_info(&docker)?;
    let effective_cgroup_parent =
        resolve_effective_cgroup_parent(&docker, explicit_cgroup_parent, &runtime_info_stdout);

    let image = resolve_runtime_image(&docker, &repo, image_profile, image_override)?;

    let branch_name = branch
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_branch_name(agent, task_id));
    let base_branch = resolve_base_branch(&repo, pr_base);
    let workspace = prepare_workspace_clone(&repo, &branch_name, &base_branch, &docker)?;
    let candidate_custody = if let Some(oid) = candidate {
        // Keep the candidate's committed governance intact. A fresh branch
        // journal would invalidate the exact material being validated.
        checkout_candidate(&repo, &workspace, oid, task_id)?;
        let task = task_id.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "CONTAINER_CANDIDATE_REQUIRES_LOCAL_TASK: --task-id is required".into(),
            )
        })?;
        Some(crate::core::todo::verify_host_live_claim_for_candidate(
            &repo,
            &workspace.path,
            agent,
            task,
            &workspace.branch,
            oid,
            &workspace.base_commit,
        )?)
    } else {
        workspace::initialize_workbranch_governance_at(
            &workspace.path,
            agent,
            Some(&workspace.base_branch),
            Some(&workspace.base_commit),
        )?;
        None
    };

    let mut spec = build_docker_spec(
        &docker,
        &repo,
        &workspace.path,
        &image,
        agent,
        user_cmd,
        &workspace.branch,
        &workspace.base_branch,
        memory,
        cpus,
        effective_cgroup_parent.as_deref(),
        task_id,
        inherit_env,
        local_only,
    )?;

    let _policy_view = if local_policy {
        let view = policy_view::prepare(&repo, &workspace.base_commit)?;
        if let Some(ref custody) = candidate_custody {
            let custody_path = view
                .path()
                .join(".git")
                .join(crate::core::todo::CONTAINER_CANDIDATE_CUSTODY_FILENAME);
            let encoded = serde_json::to_vec_pretty(custody).map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "CONTAINER_CANDIDATE_CUSTODY_ENCODE: {e}"
                ))
            })?;
            fs::write(&custody_path, encoded).map_err(error::DecapodError::IoError)?;
        }
        let source = view.path().join(".git");
        let target = repo.join(".git");
        for path in [&source, &target] {
            if path
                .to_str()
                .is_none_or(|s| s.contains([':', ',', '\n', '\r']))
            {
                return Err(error::DecapodError::PathError(
                    "invalid policy mount path".into(),
                ));
            }
        }
        spec.args.splice(
            1..1,
            [
                "-v".into(),
                format!("{}:{}:ro", source.display(), target.display()),
            ],
        );
        Some(view)
    } else {
        None
    };

    spec.args.splice(
        1..1,
        [
            "--label".to_owned(),
            format!(
                "org.decapod.invocation={}",
                workspace.ownership.invocation()
            ),
        ],
    );
    let _signer_server = prepare_container_signer_server(
        &repo,
        &workspace.path,
        &docker,
        workspace.ownership.invocation(),
        &mut spec,
    )?;
    let _ = crate::core::workspace_ledger::register_container_artifact(
        &repo,
        &workspace.path,
        crate::core::workspace_ledger::ManagedResourceKind::Container,
        workspace.ownership.invocation(),
        &docker,
        &spec.container_name,
        Some(workspace.branch.clone()),
        task_id.map(str::to_string),
    );

    let start = Instant::now();
    let output = execute_container_with_timeout(&docker, &spec.args, timeout_seconds).map_err(
        |exec_err| {
            // Killing the client does not guarantee a daemon-owned container
            // stopped. Remove only the unique name allocated by this invocation.
            let cleanup_result = container_runtime::remove_container_for_invocation(&docker, &spec.container_name, &workspace.path, Some(workspace.ownership.invocation()));
            if let Err(cleanup_err) = cleanup_result {
                return auto_remediable_validation_error(
                    "container_cleanup_incomplete",
                    format!("{exec_err}; container {} cleanup failed: {cleanup_err}; workspace preserved at {}", spec.container_name, workspace.path.display()),
                    "Agent: restore runtime access and run workspace prune after preserving any work; do not assume container cleanup succeeded.",
                );
            }
            let sync_msg = if local_only {
                "branch foldback: skipped for local-only container run".to_string()
            } else {
                match sync_workspace_branch_to_host_repo(&repo, &workspace.path, &workspace.branch)
                {
                    Ok(_) => "branch foldback: synced to host repo after container termination"
                        .to_string(),
                    Err(sync_err) => format!(
                        "branch foldback: sync failed after container termination: {sync_err}"
                    ),
                }
            };
            // A failed execution may have uncommitted work or a branch that
            // could not be returned. Keep the original files, including ignored
            // diagnostics, even when the caller did not request retention.
            let retention = cleanup_workspace_clone(&workspace, keep_worktree, false, false)
                .map(|state| format!("workspace {state} at {}", workspace.path.display()))
                .unwrap_or_else(|error| format!("workspace cleanup refused: {error}"));
            auto_remediable_validation_error(
                "container_runtime_terminated",
                format!(
                    "container runtime terminated before normal completion: {exec_err}\n{sync_msg}\n{retention}"
                ),
                "Agent: address the runtime or sync diagnostic below, then retry the same container command.",
            )
        },
    )?;
    let elapsed = start.elapsed().as_secs();

    let status = if output.status.success() {
        "ok"
    } else {
        "error"
    };
    let (branch_returned_to_host, publication) = finalize_container_branch(
        output.status.success(), local_only, push, pr,
        || sync_workspace_branch_to_host_repo(&repo, &workspace.path, &workspace.branch),
        || push_branch_to_origin(&repo, &workspace.branch),
        || publish_container_workspace(&workspace, pr_title, pr_body),
    ).map_err(|error| {
        auto_remediable_validation_error(
            "container_workspace_finalization_failed",
            format!("{error}; workspace preserved at {}", workspace.path.display()),
            "Agent: inspect the retained workspace, repair the reported foldback or publication gate, and resume through `decapod validate` and `decapod workspace publish`; do not discard its files.",
        )
    })?;

    let cleanup_state = cleanup_workspace_clone(
        &workspace,
        keep_worktree,
        output.status.success(),
        branch_returned_to_host,
    )?;
    // Bounded daemonless reconciliation on container exit (#2034).
    let _ = crate::core::workspace_gc::reconcile_bounded(&repo, "container.exit", false);

    let summary = json!({
        "ts": time::now_epoch_z(),
        "cmd": "container.run",
        "status": status,
        "agent": agent,
        "runtime": docker,
        "cgroup_parent": effective_cgroup_parent,
        "image": image,
        "container_name": spec.container_name,
        "repo": repo,
        "workspace": workspace.path,
        "worktree": workspace.path,
        "branch": workspace.branch,
        "base_branch": workspace.base_branch,
        "isolation_backend": workspace.backend,
        "local_only": local_only,
        "task_id": task_id,
        "push": push,
        "pr": pr,
        "publication": publication,
        "keep_worktree": keep_worktree,
        "workspace_cleanup": cleanup_state,
        "branch_returned_to_host": branch_returned_to_host,
        "exit_code": output.status.code(),
        "elapsed_seconds": elapsed,
        "stdout": String::from_utf8_lossy(&output.stdout),
        "stderr": String::from_utf8_lossy(&output.stderr)
    });

    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let (code, next_action) = classify_container_failure(&stdout, &stderr);
        return Err(auto_remediable_validation_error(
            code,
            format!(
                "Container command failed (exit {:?})\nstdout:\n{}\nstderr:\n{}\nworkspace {} at {}",
                output.status.code(),
                stdout.trim(),
                stderr.trim(),
                cleanup_state,
                workspace.path.display()
            ),
            next_action,
        ));
    }
    Ok(RunSummary { value: summary })
}

fn resolve_base_branch(repo_root: &Path, explicit: Option<&str>) -> String {
    workspace::resolve_base_branch(repo_root, explicit)
}

fn execute_container_with_timeout(
    runtime: &str,
    args: &[String],
    timeout_seconds: u64,
) -> Result<std::process::Output, error::DecapodError> {
    Command::new(runtime).args(args)
        .bounded_output(Duration::from_secs(timeout_seconds))
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut {
                auto_remediable_validation_error(
                    "container_command_timeout", err.to_string(),
                    "Agent: inspect the runtime and command, then retry after resolving the timeout.",
                )
            } else { error::DecapodError::IoError(err) }
        })
}

fn resolve_repo_path(repo_override: Option<&str>) -> Result<PathBuf, error::DecapodError> {
    let cwd = std::env::current_dir().map_err(error::DecapodError::IoError)?;
    resolve_repo_path_from(repo_override, &cwd)
}

fn resolve_repo_path_from(
    repo_override: Option<&str>,
    cwd: &Path,
) -> Result<PathBuf, error::DecapodError> {
    let base = if let Some(path) = repo_override {
        PathBuf::from(path)
    } else {
        cwd.to_path_buf()
    };
    let canonical = base.canonicalize().map_err(error::DecapodError::IoError)?;
    if repo_override.is_none()
        && let Ok(main_root) = workspace::get_main_repo_root(&canonical)
    {
        return main_root
            .canonicalize()
            .map_err(error::DecapodError::IoError);
    }
    Ok(canonical)
}

fn override_file_path(repo_root: &Path) -> PathBuf {
    repo_root.join(".decapod").join("OVERRIDE.md")
}

fn container_runtime_disabled(repo_root: &Path) -> Result<bool, error::DecapodError> {
    let path = override_file_path(repo_root);
    if !path.exists() {
        return Ok(false);
    }
    let content = fs::read_to_string(path).map_err(error::DecapodError::IoError)?;
    Ok(content.contains(CONTAINER_DISABLE_MARKER))
}

fn clear_container_runtime_override(repo_root: &Path) -> Result<bool, error::DecapodError> {
    let path = override_file_path(repo_root);
    if !path.exists() {
        return Ok(false);
    }
    let content = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
    if !content.contains(CONTAINER_DISABLE_MARKER) {
        return Ok(false);
    }

    let lines: Vec<&str> = content.lines().collect();
    let marker_index = lines
        .iter()
        .position(|line| line.trim() == CONTAINER_DISABLE_MARKER)
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "container override marker exists but could not be located".to_string(),
            )
        })?;

    let mut start = marker_index;
    while start > 0 {
        let candidate = lines[start - 1].trim();
        if candidate == "### plugins/CONTAINER" {
            start -= 1;
            break;
        }
        if candidate.is_empty() {
            start -= 1;
            continue;
        }
        break;
    }

    let mut end = marker_index + 1;
    while end < lines.len() {
        let candidate = lines[end].trim();
        if candidate.starts_with("reason:")
            || candidate.starts_with("remediation:")
            || candidate.starts_with("warning:")
            || candidate == "## Runtime Guard Override (auto-generated)"
            || candidate.is_empty()
        {
            end += 1;
            continue;
        }
        break;
    }

    let mut rebuilt: Vec<&str> = Vec::with_capacity(lines.len().saturating_sub(end - start));
    rebuilt.extend_from_slice(&lines[..start]);
    rebuilt.extend_from_slice(&lines[end..]);
    let mut cleaned = rebuilt.join("\n");
    if !cleaned.is_empty() {
        cleaned.push('\n');
    }
    fs::write(path, cleaned).map_err(error::DecapodError::IoError)?;
    Ok(true)
}

pub(crate) fn heal_container_runtime_override(
    repo_root: &Path,
) -> Result<ContainerRuntimeOverrideHeal, error::DecapodError> {
    // Runtime recovery is needed only for an existing disabled-runtime override.
    // Ordinary local validation must not probe or start an unrelated engine.
    if !container_runtime_disabled(repo_root)? {
        return Ok(ContainerRuntimeOverrideHeal::Unchanged);
    }
    match container_runtime::find_container_runtime() {
        Ok(runtime) if ensure_container_runtime_access(&runtime).is_ok() => {
            if clear_container_runtime_override(repo_root)? {
                Ok(ContainerRuntimeOverrideHeal::Cleared)
            } else {
                Ok(ContainerRuntimeOverrideHeal::Unchanged)
            }
        }
        _ => Ok(ContainerRuntimeOverrideHeal::Unchanged),
    }
}

fn repo_root_from_store(store: &Store) -> Result<PathBuf, error::DecapodError> {
    store
        .root
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "unable to resolve repo root from store root".to_string(),
            )
        })
}

fn ensure_container_runtime_access(runtime: &str) -> Result<(), error::DecapodError> {
    ensure_container_runtime_access_with_info(runtime).map(|_| ())
}

fn ensure_container_runtime_access_with_info(runtime: &str) -> Result<String, error::DecapodError> {
    let mut output = Command::new(runtime)
        .arg("info")
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }

    let mut machine_start_output = None;
    if runtime == "podman" && podman_machine_start_supported() {
        let started = start_podman_machine_quietly(runtime)?;
        machine_start_output = Some(started);

        // `podman machine start` reports an error when the machine is already
        // running. The info retry is authoritative and also handles that case.
        output = Command::new(runtime)
            .arg("info")
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(error::DecapodError::IoError)?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let combined = format!("{stderr}\n{stdout}").to_lowercase();
    let uid = current_uid_gid()
        .map(|(u, g)| format!("uid={u}, gid={g}"))
        .unwrap_or_else(|| "uid/gid unavailable".to_string());
    let docker_host = std::env::var("DOCKER_HOST").unwrap_or_else(|_| "<unset>".to_string());
    let xdg_runtime_dir =
        std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "<unset>".to_string());

    let remediation = if combined.contains("permission denied")
        || combined.contains("got permission denied")
        || combined.contains("operation not permitted")
    {
        "Container runtime access denied. Agent should request elevated runtime permission or ask for user runtime access if host policy blocks it."
    } else if combined.contains("cannot connect")
        || combined.contains("is the docker daemon running")
        || combined.contains("connection refused")
        || combined.contains("no such file or directory")
    {
        "Container runtime is installed but unavailable. Agent should verify daemon status and ask the user to start the host service only if needed."
    } else {
        "Runtime preflight failed. Agent should verify Docker/Podman daemon availability and user permissions, then retry."
    };

    Err(auto_remediable_validation_error(
        "container_runtime_preflight_failed",
        format!(
            "Container runtime preflight failed.\n\
runtime: {}\n\
probe: `{}`\n\
{}\n\
context: {}, DOCKER_HOST={}, XDG_RUNTIME_DIR={}\n\
stderr:\n{}\n\
stdout:\n{}{}",
            runtime,
            "info",
            remediation,
            uid,
            docker_host,
            xdg_runtime_dir,
            stderr,
            stdout,
            format_machine_start_diagnostic(machine_start_output.as_ref())
        ),
        "Agent: inspect runtime preflight output; if a host service or permission change is required, ask the user for that exact action.",
    ))
}

fn podman_machine_start_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

fn podman_machine_start_args() -> [&'static str; 5] {
    [
        "machine",
        "start",
        "--quiet",
        "--no-info",
        "--update-connection=false",
    ]
}

/// Enforce the macOS/cross-platform headless VM startup invariant (#1417):
/// Podman's `applehv` provider adds `--gui` and virtual display/input devices
/// when debug logging is enabled, so automatic/diagnostic startup paths must
/// never pass debug/trace log levels or GUI flags.
fn verify_headless_podman_machine_args(args: &[&str]) -> Result<(), String> {
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        let lower = arg.to_ascii_lowercase();
        if lower == "--gui" {
            return Err("headless podman machine start forbids --gui".into());
        }
        if let Some(level) = lower
            .strip_prefix("--log-level=")
            .or_else(|| lower.strip_prefix("-l="))
            && matches!(level, "debug" | "trace")
        {
            return Err(format!(
                "headless podman machine start forbids debug/trace log level ({arg})"
            ));
        }
        if matches!(lower.as_str(), "--log-level" | "-l")
            && let Some(next) = iter.next()
            && matches!(next.to_ascii_lowercase().as_str(), "debug" | "trace")
        {
            return Err(format!(
                "headless podman machine start forbids debug/trace log level ({arg} {next})"
            ));
        }
    }
    Ok(())
}

/// Verify a `vfkit` command line remains strictly headless (no `--gui` window
/// or virtual display/input devices that steal macOS focus, #1417).
#[cfg(test)]
fn verify_headless_vfkit_args(args: &[&str]) -> Result<(), String> {
    for arg in args {
        let lower = arg.to_ascii_lowercase();
        if lower == "--gui" {
            return Err("vfkit arguments contain --gui".into());
        }
        if lower.contains("virtio-gpu")
            || lower.contains("virtio-input")
            || lower.contains("virtio-keyboard")
            || lower.contains("virtio-pointing")
            || lower.contains("apple-pointing")
            || lower.contains("keyboard")
            || lower.contains("pointing")
        {
            return Err(format!(
                "vfkit arguments contain display/input device: {arg}"
            ));
        }
    }
    Ok(())
}

fn start_podman_machine_quietly(
    runtime: &str,
) -> Result<std::process::Output, error::DecapodError> {
    let args = podman_machine_start_args();
    verify_headless_podman_machine_args(&args).map_err(error::DecapodError::ValidationError)?;
    Command::new(runtime)
        .args(args)
        .env_remove("PODMAN_LOG_LEVEL")
        .env_remove("CONTAINERS_LOG_LEVEL")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)
}

fn format_machine_start_diagnostic(output: Option<&std::process::Output>) -> String {
    let Some(output) = output else {
        return String::new();
    };

    format!(
        "\n\npodman machine start (headless):\n{}{}",
        String::from_utf8_lossy(&output.stderr).trim(),
        if output.stdout.is_empty() {
            String::new()
        } else {
            format!("\n{}", String::from_utf8_lossy(&output.stdout).trim())
        }
    )
}

fn push_branch_to_origin(repo: &Path, branch: &str) -> Result<(), error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("push")
        .arg("-u")
        .arg("origin")
        .arg(branch)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if output.status.success() {
        return Ok(());
    }
    Err(error::DecapodError::ValidationError(format!(
        "host push failed for branch '{}': {}",
        branch,
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn default_image_for_profile(profile: ImageProfile) -> &'static str {
    match profile {
        ImageProfile::DebianSlim => "rust:1.96.1",
        ImageProfile::Alpine => "alpine:3.20",
    }
}

const DECAPOD_IMAGE_REPOSITORY: &str = "ghcr.io/decapodlabs/decapod";

fn resolve_runtime_image(
    runtime: &str,
    repo: &Path,
    profile: ImageProfile,
    image_override: Option<&str>,
) -> Result<String, error::DecapodError> {
    if let Some(image) = image_override {
        return Ok(image.to_string());
    }
    match profile {
        ImageProfile::DebianSlim => Ok(default_image_for_profile(profile).to_string()),
        ImageProfile::Alpine => ensure_local_generated_workspace_image(runtime, repo),
    }
}

fn ensure_local_generated_workspace_image(
    runtime: &str,
    repo: &Path,
) -> Result<String, error::DecapodError> {
    let repo_slug = repo
        .file_name()
        .and_then(|s| s.to_str())
        .map(sanitize_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "repo".to_string());
    let image_tag = format!("decapod-local-{repo_slug}:workspace");

    let dockerfile = prepare_generated_container_profile(repo)?;

    let local_binary_fallback = env_bool("DECAPOD_CONTAINER_LOCAL_BINARY_FALLBACK", false);
    let mut build = Command::new(runtime);
    build.arg("build").arg("-f").arg(&dockerfile);
    build.arg("--build-arg").arg(format!(
        "DECAPOD_IMAGE={DECAPOD_IMAGE_REPOSITORY}:v{}-alpine",
        env!("CARGO_PKG_VERSION")
    ));
    if local_binary_fallback {
        build
            .arg("--build-arg")
            .arg("DECAPOD_IMAGE=debian:bookworm-slim")
            .arg("--build-arg")
            .arg("DECAPOD_USE_LOCAL_BINARY=1");
    }
    let output = build
        .arg("-t")
        .arg(&image_tag)
        .arg(repo)
        .bounded_output(BUILD_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(auto_remediable_validation_error(
            "container_image_build_failed",
            format!(
                "Failed to build local generated workspace image '{}'\nstdout:\n{}\nstderr:\n{}",
                image_tag,
                String::from_utf8_lossy(&output.stdout).trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
            "Agent: fix Dockerfile/package resolution for the local image, then retry the container run.",
        ));
    }

    Ok(image_tag)
}

pub fn prepare_generated_container_profile(repo: &Path) -> Result<PathBuf, error::DecapodError> {
    let generated_dir = repo.join(".decapod").join("managed");
    crate::core::fs_permissions::ensure_private_dir(&generated_dir)
        .map_err(error::DecapodError::IoError)?;

    stage_current_decapod_binary(&generated_dir)?;

    migrate_legacy_managed_dockerfile(repo)?;
    let dockerfile = managed_dockerfile_path(repo);
    if !dockerfile.exists() {
        let contents = generated_dockerfile_for_repo(repo);
        crate::core::fs_permissions::write_private(&dockerfile, contents)
            .map_err(error::DecapodError::IoError)?;
    }
    Ok(dockerfile)
}

/// Refresh only the release-bound header of the managed workspace Dockerfile.
/// Project-specific packages and commands remain authored workspace content.
pub fn refresh_managed_dockerfile_release(repo: &Path) -> Result<bool, error::DecapodError> {
    let dockerfile = managed_dockerfile_path(repo);
    if !dockerfile.exists() {
        prepare_generated_container_profile(repo)?;
        return Ok(true);
    }

    let current = fs::read_to_string(&dockerfile).map_err(error::DecapodError::IoError)?;
    let expected = generated_dockerfile_for_repo(repo);
    let expected_image = dockerfile_arg_value(&expected, "DECAPOD_IMAGE").ok_or_else(|| {
        error::DecapodError::ValidationError(
            "generated managed Dockerfile is missing DECAPOD_IMAGE".to_string(),
        )
    })?;
    let expected_version = expected_managed_decapod_version();
    let mut updated = String::with_capacity(current.len());
    let mut changed = false;
    for original in current.split_inclusive('\n') {
        let (line, ending) = original
            .strip_suffix("\r\n")
            .map(|line| (line, "\r\n"))
            .or_else(|| original.strip_suffix('\n').map(|line| (line, "\n")))
            .unwrap_or((original, ""));
        if line.trim_start().starts_with("ARG DECAPOD_IMAGE=") {
            let replacement = format!("ARG DECAPOD_IMAGE={expected_image}");
            changed |= line != replacement;
            updated.push_str(&replacement);
        } else if line.trim_start().starts_with("ARG DECAPOD_VERSION=") {
            let replacement = format!("ARG DECAPOD_VERSION={expected_version}");
            changed |= line != replacement;
            updated.push_str(&replacement);
        } else {
            updated.push_str(line);
        }
        updated.push_str(ending);
    }
    if changed {
        crate::core::fs_permissions::write_private(&dockerfile, updated)
            .map_err(error::DecapodError::IoError)?;
    }
    Ok(changed)
}

pub fn managed_dockerfile_path(repo: &Path) -> PathBuf {
    repo.join(MANAGED_DOCKERFILE_REL_PATH)
}

/// Evaluating Decapod release that managed workspace Dockerfiles must declare.
pub fn expected_managed_decapod_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Default (debian) image tag for the evaluating release.
pub fn expected_managed_decapod_image(release: &str) -> String {
    format!("{DECAPOD_IMAGE_REPOSITORY}:v{release}-debian")
}

/// Accepted alpine image tag for the evaluating release.
pub fn expected_managed_decapod_image_alpine(release: &str) -> String {
    format!("{DECAPOD_IMAGE_REPOSITORY}:v{release}-alpine")
}

/// Parse `ARG NAME=value` lines from a managed Dockerfile.
pub fn dockerfile_arg_value(content: &str, arg_name: &str) -> Option<String> {
    let prefix = format!("ARG {arg_name}=");
    content.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix(&prefix)
            .map(|value| value.trim().to_string())
    })
}

/// True when the managed Dockerfile image/version header matches the evaluating release.
///
/// Issue #1154: validate must fail closed when the managed workspace image is
/// still pinned to an older Decapod release after self-heal has run. Project
/// package/command mutations below the header remain allowed.
pub fn managed_dockerfile_matches_release(content: &str, release: &str) -> Result<(), String> {
    if !content.contains("# Generated by decapod container profile") {
        return Err(
            "managed Dockerfile is missing the Decapod container-profile marker; regenerate with `decapod validate` or container profile setup"
                .to_string(),
        );
    }
    let observed_version = dockerfile_arg_value(content, "DECAPOD_VERSION");
    let observed_image = dockerfile_arg_value(content, "DECAPOD_IMAGE");
    let expected_version = release.to_string();
    let expected_debian = expected_managed_decapod_image(release);
    let expected_alpine = expected_managed_decapod_image_alpine(release);

    match observed_version.as_deref() {
        Some(version) if version == expected_version => {}
        Some(version) => {
            return Err(format!(
                "ARG DECAPOD_VERSION={version} does not match evaluating Decapod release {expected_version}; refresh the managed Dockerfile header"
            ));
        }
        None => {
            return Err(format!(
                "ARG DECAPOD_VERSION is missing; expected {expected_version}"
            ));
        }
    }

    match observed_image.as_deref() {
        Some(image) if image == expected_debian || image == expected_alpine => Ok(()),
        Some(image) => Err(format!(
            "ARG DECAPOD_IMAGE={image} does not match evaluating Decapod release {expected_version} (expected {expected_debian} or {expected_alpine})"
        )),
        None => Err(format!(
            "ARG DECAPOD_IMAGE is missing; expected {expected_debian} (or alpine variant)"
        )),
    }
}

/// Rename the pre-0.83 managed workspace Dockerfile without overwriting edits.
pub fn migrate_legacy_managed_dockerfile(repo: &Path) -> Result<bool, error::DecapodError> {
    let current = managed_dockerfile_path(repo);
    let legacy = repo.join(LEGACY_MANAGED_DOCKERFILE_REL_PATH);
    if current.exists() || !legacy.exists() {
        return Ok(false);
    }

    fs::rename(legacy, current).map_err(error::DecapodError::IoError)?;
    Ok(true)
}

fn stage_current_decapod_binary(generated_dir: &Path) -> Result<PathBuf, error::DecapodError> {
    let current_exe = std::env::current_exe().map_err(error::DecapodError::IoError)?;
    let staged = generated_dir.join("decapod");
    fs::copy(&current_exe, &staged).map_err(error::DecapodError::IoError)?;
    make_executable(&staged)?;
    Ok(staged)
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), error::DecapodError> {
    use std::os::unix::fs::PermissionsExt;

    let mut perms = fs::metadata(path)
        .map_err(error::DecapodError::IoError)?
        .permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).map_err(error::DecapodError::IoError)
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), error::DecapodError> {
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct ProjectCapabilities {
    primary_language: Option<ProjectLanguage>,
    rust: bool,
    node: bool,
    python: bool,
    go: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectLanguage {
    Rust,
    Go,
    Python,
    Node,
    Ruby,
    Java,
}

#[derive(Debug, Clone, Serialize)]
struct DockerfileTemplateSchemaComponent {
    schema_version: &'static str,
    path: &'static str,
    generator: &'static str,
    regenerate_hint: &'static str,
    base_images: BTreeMap<&'static str, &'static str>,
    required_packages: Vec<&'static str>,
    stack_packages: BTreeMap<&'static str, Vec<&'static str>>,
    apt_required_packages: Vec<&'static str>,
    apt_stack_packages: BTreeMap<&'static str, Vec<&'static str>>,
    extra_packages_env: &'static str,
    legacy_extra_packages_env: &'static str,
}

fn dockerfile_template_schema_component() -> DockerfileTemplateSchemaComponent {
    let mut base_images = BTreeMap::new();
    base_images.insert("decapod", DECAPOD_IMAGE_REPOSITORY);

    let mut stack_packages = BTreeMap::new();
    stack_packages.insert("rust", vec!["rust", "cargo"]);
    stack_packages.insert("node", vec!["nodejs", "npm"]);
    stack_packages.insert("python", vec!["python3", "py3-pip"]);
    stack_packages.insert("go", vec!["go"]);
    stack_packages.insert("ruby", vec!["ruby", "ruby-dev"]);
    stack_packages.insert("java", vec!["openjdk21"]);

    let mut apt_stack_packages = BTreeMap::new();
    apt_stack_packages.insert("rust", vec!["rustc", "cargo", "build-essential"]);
    apt_stack_packages.insert("node", vec!["nodejs", "npm"]);
    apt_stack_packages.insert("python", vec!["python3", "python3-pip"]);
    apt_stack_packages.insert("go", vec!["golang-go"]);
    apt_stack_packages.insert("ruby", vec!["ruby", "ruby-dev"]);
    apt_stack_packages.insert("java", vec!["openjdk-17-jdk"]);

    DockerfileTemplateSchemaComponent {
        schema_version: "1.0.0",
        path: MANAGED_DOCKERFILE_REL_PATH,
        generator: "container::generated_dockerfile_for_repo",
        regenerate_hint: "decapod auto container run --image-profile alpine",
        base_images,
        required_packages: vec![
            "git",
            "openssh-client",
            "ca-certificates",
            "bash",
            "curl",
            "coreutils",
            "sqlite-libs",
        ],
        stack_packages,
        apt_required_packages: vec![
            "git",
            "openssh-client",
            "ca-certificates",
            "bash",
            "curl",
            "coreutils",
            "libsqlite3-0",
        ],
        apt_stack_packages,
        extra_packages_env: "DECAPOD_CONTAINER_SYSTEM_PACKAGES",
        legacy_extra_packages_env: "DECAPOD_CONTAINER_APK_PACKAGES",
    }
}

fn detect_project_capabilities(repo: &Path) -> ProjectCapabilities {
    let primary_language = detect_primary_language_from_config(repo);
    ProjectCapabilities {
        primary_language,
        rust: repo.join("Cargo.toml").exists(),
        node: repo.join("package.json").exists()
            || repo.join("pnpm-lock.yaml").exists()
            || repo.join("yarn.lock").exists(),
        python: repo.join("pyproject.toml").exists()
            || repo.join("requirements.txt").exists()
            || repo.join("poetry.lock").exists(),
        go: repo.join("go.mod").exists(),
    }
}

fn detect_primary_language_from_config(repo: &Path) -> Option<ProjectLanguage> {
    let config = repo.join(".decapod").join("config.toml");
    let content = fs::read_to_string(config).ok()?;
    let parsed: toml::Value = toml::from_str(&content).ok()?;
    let languages = parsed
        .get("repo")
        .and_then(|repo| repo.get("primary_languages"))
        .and_then(|value| value.as_array())?;
    languages
        .iter()
        .filter_map(|value| value.as_str())
        .find_map(ProjectLanguage::from_config_value)
}

impl ProjectLanguage {
    fn from_config_value(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "rust" => Some(Self::Rust),
            "go" | "golang" => Some(Self::Go),
            "python" | "python3" => Some(Self::Python),
            "node" | "nodejs" | "javascript" | "typescript" => Some(Self::Node),
            "ruby" => Some(Self::Ruby),
            "java" | "jvm" => Some(Self::Java),
            _ => None,
        }
    }

    fn package_key(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::Python => "python",
            Self::Node => "node",
            Self::Ruby => "ruby",
            Self::Java => "java",
        }
    }
}

pub fn generated_dockerfile_for_repo(repo: &Path) -> String {
    let capabilities = detect_project_capabilities(repo);
    render_generated_dockerfile(&capabilities)
}

fn render_generated_dockerfile(capabilities: &ProjectCapabilities) -> String {
    let component = dockerfile_template_schema_component();
    let extra = std::env::var(component.extra_packages_env)
        .or_else(|_| std::env::var(component.legacy_extra_packages_env))
        .unwrap_or_default();
    let mut apk_pkgs: BTreeSet<String> = component
        .required_packages
        .iter()
        .map(|pkg| (*pkg).to_string())
        .collect();
    let mut apt_pkgs: BTreeSet<String> = component
        .apt_required_packages
        .iter()
        .map(|pkg| (*pkg).to_string())
        .collect();
    add_project_packages(
        &mut apk_pkgs,
        &component.stack_packages,
        capabilities,
        &extra,
    );
    add_project_packages(
        &mut apt_pkgs,
        &component.apt_stack_packages,
        capabilities,
        "",
    );
    for pkg in extra.split_whitespace().filter(|s| !s.trim().is_empty()) {
        apt_pkgs.insert(pkg.trim().to_string());
    }
    let apk_pkg_line = apk_pkgs.into_iter().collect::<Vec<_>>().join(" ");
    let apt_pkg_line = apt_pkgs.into_iter().collect::<Vec<_>>().join(" ");
    let decapod_version = env!("CARGO_PKG_VERSION");
    let decapod_image_repository = component
        .base_images
        .get("decapod")
        .copied()
        .unwrap_or(DECAPOD_IMAGE_REPOSITORY);
    let decapod_image = format!("{decapod_image_repository}:v{decapod_version}-debian");
    format!(
        include_str!("container/Dockerfile.template"),
        decapod_image = decapod_image,
        decapod_version = decapod_version,
        apk_pkg_line = apk_pkg_line,
        apt_pkg_line = apt_pkg_line
    )
}

fn add_project_packages(
    pkgs: &mut BTreeSet<String>,
    stack_packages: &BTreeMap<&'static str, Vec<&'static str>>,
    capabilities: &ProjectCapabilities,
    extra: &str,
) {
    if capabilities.node {
        for pkg in stack_packages
            .get("node")
            .into_iter()
            .flat_map(|v| v.iter())
        {
            pkgs.insert((*pkg).to_string());
        }
    }
    if capabilities.python {
        for pkg in stack_packages
            .get("python")
            .into_iter()
            .flat_map(|v| v.iter())
        {
            pkgs.insert((*pkg).to_string());
        }
    }
    if capabilities.go {
        for pkg in stack_packages.get("go").into_iter().flat_map(|v| v.iter()) {
            pkgs.insert((*pkg).to_string());
        }
    }
    if capabilities.rust {
        for pkg in stack_packages
            .get("rust")
            .into_iter()
            .flat_map(|v| v.iter())
        {
            pkgs.insert((*pkg).to_string());
        }
    }
    if let Some(language) = capabilities.primary_language {
        for pkg in stack_packages
            .get(language.package_key())
            .into_iter()
            .flat_map(|v| v.iter())
        {
            pkgs.insert((*pkg).to_string());
        }
    }
    for p in extra.split_whitespace().filter(|s| !s.trim().is_empty()) {
        pkgs.insert(p.trim().to_string());
    }
}

fn current_uid_gid() -> Option<(String, String)> {
    let uid = Command::new("id")
        .arg("-u")
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    let gid = Command::new("id")
        .arg("-g")
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !uid.status.success() || !gid.status.success() {
        return None;
    }
    let uid_s = String::from_utf8_lossy(&uid.stdout).trim().to_string();
    let gid_s = String::from_utf8_lossy(&gid.stdout).trim().to_string();
    if uid_s.is_empty() || gid_s.is_empty() {
        return None;
    }
    Some((uid_s, gid_s))
}

fn run_git(repo: &Path, args: &[&str]) -> Result<(), error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if output.status.success() {
        return Ok(());
    }
    Err(error::DecapodError::ValidationError(format!(
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

fn checkout_candidate(
    repo: &Path,
    workspace: &WorkspaceSpec,
    oid: &str,
    task_id: Option<&str>,
) -> Result<(), error::DecapodError> {
    let invalid = || {
        error::DecapodError::ValidationError(
            "CONTAINER_CANDIDATE_MISMATCH: expected the full local task branch tip descending from the accepted base".into(),
        )
    };
    let reference = format!("refs/heads/{}", workspace.branch);
    let tasks = workspace::extract_task_ids_from_branch(&workspace.branch);
    if oid.len() != workspace.base_commit.len()
        || !oid.bytes().all(|byte| byte.is_ascii_hexdigit())
        || !task_id.is_some_and(|task| tasks.iter().any(|id| id == task))
    {
        return Err(invalid());
    }
    run_git(repo, &["check-ref-format", &reference])?;
    // Fetch into the disposable clone, without importing host configuration.
    // Compare the fetched object itself so a concurrent ref move fails closed.
    run_git(
        &workspace.path,
        &[
            "fetch",
            "--no-tags",
            "--",
            repo.to_str().ok_or_else(invalid)?,
            &reference,
        ],
    )?;
    let tip = Command::new("git")
        .current_dir(&workspace.path)
        .args(["rev-parse", "--verify", "FETCH_HEAD^{commit}"])
        .bounded_output(CONTROL_TIMEOUT)?;
    if !tip.status.success() || String::from_utf8_lossy(&tip.stdout).trim() != oid {
        return Err(invalid());
    }
    run_git(
        &workspace.path,
        &["merge-base", "--is-ancestor", &workspace.base_commit, oid],
    )
    .map_err(|_| invalid())?;
    run_git(&workspace.path, &["merge", "--ff-only", "--no-edit", oid])
}

fn prepare_workspace_clone(
    repo: &Path,
    branch: &str,
    base_branch: &str,
    runtime: &str,
) -> Result<WorkspaceSpec, error::DecapodError> {
    let start_oid = workspace::preferred_base_oid(repo, base_branch).ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "WORKSPACE_BASE_UNRESOLVED: {base_branch}; no workspace was created"
        ))
    })?;
    let workspaces_root = repo.join(".decapod").join("workspaces");
    crate::core::fs_permissions::ensure_private_dir(&workspaces_root)
        .map_err(error::DecapodError::IoError)?;
    let _admission_lease = crate::core::workspace_lifecycle::acquire_admission_lease(repo)?;
    let admission = crate::core::workspace_capacity::admit_new_workspace(
        repo,
        &workspaces_root,
        &start_oid,
        true,
        None,
    )?;

    let suffix = crate::core::ulid::new_ulid().to_lowercase();
    let dir_name = format!("{}-{}", sanitize_branch_component(branch), &suffix);
    let workspace_path = workspaces_root.join(dir_name);
    let workspace_path_str = workspace_path
        .to_str()
        .ok_or_else(|| error::DecapodError::PathError("invalid workspace path".to_string()))?;

    let mut ownership = crate::core::workspace_lifecycle::reserve(repo, &workspace_path, true)?;
    ownership.require_container(runtime)?;
    let base_ref = format!("refs/heads/{base_branch}");
    // Never use mutable hardlink aliasing (--local). Prefer COW reflink object
    // copy when configured/capable, falling back to isolated --no-local clone.
    let mut actual_isolation = crate::core::workspace_ledger::IsolationMode::StandaloneClone;
    let clone_output = if git_ref_exists(repo, &base_ref)? {
        Command::new("git")
            .arg("clone")
            .arg("--no-local")
            .arg("--branch")
            .arg(base_branch)
            .arg("--single-branch")
            .arg(repo)
            .arg(workspace_path_str)
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(error::DecapodError::IoError)?
    } else {
        Command::new("git")
            .arg("clone")
            .arg("--no-local")
            .arg(repo)
            .arg(workspace_path_str)
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(error::DecapodError::IoError)?
    };
    if !clone_output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "git clone failed: {}",
            String::from_utf8_lossy(&clone_output.stderr).trim()
        )));
    }
    if admission.isolation_mode == crate::core::workspace_ledger::IsolationMode::ReflinkClone {
        let src_objects = repo.join(".git").join("objects");
        let dst_objects = workspace_path.join(".git").join("objects");
        let staged_objects = workspace_path.join(".git").join("objects.reflink");
        if src_objects.is_dir()
            && crate::core::workspace_capacity::try_reflink_copy_dir(&src_objects, &staged_objects)
                .unwrap_or(false)
        {
            if std::fs::remove_dir_all(&dst_objects).is_ok()
                && std::fs::rename(&staged_objects, &dst_objects).is_ok()
            {
                actual_isolation = crate::core::workspace_ledger::IsolationMode::ReflinkClone;
            } else {
                let _ = std::fs::remove_dir_all(&staged_objects);
            }
        }
    }

    // A single-branch clone can copy a stale local base. Fetch the captured
    // accepted OID from the parent store before preparing the work branch.
    let fetch_ref = format!("{start_oid}:refs/decapod/base");
    run_git(
        &workspace_path,
        &[
            "fetch",
            "--no-tags",
            repo.to_str().unwrap_or("."),
            &fetch_ref,
        ],
    )?;
    run_git(&workspace_path, &["checkout", "-B", branch, &start_oid])?;

    let _ = workspace::inherit_network_remotes_from_parent(repo, &workspace_path);
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&workspace_path)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if !head.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Cannot capture initialized container work branch".into(),
        ));
    }
    let base_commit = String::from_utf8_lossy(&head.stdout).trim().to_string();
    // The clone's copied origin/base may lag the actual accepted snapshot.
    // Keep its local read-only base view aligned with the captured creator input.
    run_git(
        &workspace_path,
        &[
            "update-ref",
            &format!("refs/remotes/origin/{base_branch}"),
            base_commit.trim(),
        ],
    )?;
    let initial_refs = workspace_refs(&workspace_path)?;
    ownership.mark_ready()?;
    let task_id = workspace::extract_task_ids_from_branch(branch)
        .into_iter()
        .next();
    let _ = crate::core::workspace_ledger::register_clone_resource(
        repo,
        &workspace_path,
        ownership.invocation(),
        ownership.directory_identity(),
        actual_isolation,
        branch,
        base_commit.trim(),
        task_id,
        Some(crate::current_agent_id()),
        Some(runtime.to_string()),
    );

    Ok(WorkspaceSpec {
        branch: branch.to_string(),
        path: workspace_path,
        base_branch: base_branch.to_string(),
        base_commit: base_commit.trim().to_string(),
        backend: if actual_isolation == crate::core::workspace_ledger::IsolationMode::ReflinkClone {
            "reflink-clone".to_string()
        } else {
            "local-clone".to_string()
        },
        ownership,
        initial_refs,
    })
}

fn git_ref_exists(repo: &Path, git_ref: &str) -> Result<bool, error::DecapodError> {
    let status = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("show-ref")
        .arg("--verify")
        .arg("--quiet")
        .arg(git_ref)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    Ok(status.status.success())
}

fn sync_workspace_branch_to_host_repo(
    repo: &Path,
    workspace: &Path,
    branch: &str,
) -> Result<(), error::DecapodError> {
    let branch_ref = format!("refs/heads/{branch}");
    if !git_ref_exists(workspace, &branch_ref)? {
        return Err(auto_remediable_validation_error(
            "container_workspace_branch_missing",
            format!("workspace branch '{branch}' does not exist; cannot sync back to host repo"),
            "Agent: retry with a freshly prepared Decapod workspace; the previous workspace did not retain the expected branch.",
        ));
    }

    let workspace_str = workspace.to_str().ok_or_else(|| {
        error::DecapodError::PathError("invalid workspace path for host sync".to_string())
    })?;
    // Git atomically rejects concurrent non-fast-forward host updates.
    let refspec = format!("{branch_ref}:{branch_ref}");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("fetch")
        .arg("--no-tags")
        .arg(workspace_str)
        .arg(&refspec)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.contains("refusing to fetch into branch")
        && matches!(current_branch(repo), Ok(current) if current == branch)
    {
        let pull_output = Command::new("git")
            .arg("-C")
            .arg(repo)
            .arg("pull")
            .arg("--ff-only")
            .arg(workspace_str)
            .arg(branch)
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(error::DecapodError::IoError)?;
        if pull_output.status.success() {
            return Ok(());
        }
        return Err(auto_remediable_validation_error(
            "container_branch_sync_checked_out",
            format!(
                "failed fast-forwarding checked-out branch '{}' from workspace '{}': {}",
                branch,
                workspace.display(),
                String::from_utf8_lossy(&pull_output.stderr).trim()
            ),
            "Agent: check out a different host branch or use a dedicated Decapod worktree, then retry branch foldback.",
        ));
    }
    Err(auto_remediable_validation_error(
        "container_branch_sync_failed",
        format!("failed syncing workspace branch '{branch}' back to host repo: {stderr}"),
        "Agent: resolve the git sync diagnostic, then retry foldback or push from the retained workspace branch.",
    ))
}

fn current_branch(repo: &Path) -> Result<String, error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["branch", "--show-current"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "failed determining current branch: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn validate_container_publication_options(
    local_only: bool,
    push: bool,
    pr: bool,
) -> Result<(), error::DecapodError> {
    if local_only && (push || pr) {
        return Err(auto_remediable_validation_error(
            "container_local_only_publication_conflict",
            "--local-only cannot be combined with --push or --pr; no container was started",
            "Agent: omit --push/--pr to keep the run local, or omit --local-only to return and publish the actual container branch.",
        ));
    }
    Ok(())
}

// Keep the side-effect ordering explicit and independently testable. Publication
// can commit staged work, so only fold back its final candidate after it succeeds.
#[allow(clippy::too_many_arguments)]
fn finalize_container_branch<T>(
    execution_succeeded: bool,
    local_only: bool,
    push: bool,
    pr: bool,
    foldback: impl FnOnce() -> Result<(), error::DecapodError>,
    push_branch: impl FnOnce() -> Result<(), error::DecapodError>,
    publish: impl FnOnce() -> Result<T, error::DecapodError>,
) -> Result<(bool, Option<T>), error::DecapodError> {
    validate_container_publication_options(local_only, push, pr)?;
    let publication = if execution_succeeded && pr {
        Some(publish()?)
    } else {
        None
    };
    let returned = if local_only {
        false
    } else {
        foldback()?;
        true
    };
    if execution_succeeded && push && !pr {
        push_branch()?;
    }
    Ok((returned, publication))
}

fn publish_container_workspace(
    workspace: &WorkspaceSpec,
    title: Option<&str>,
    body: Option<&str>,
) -> Result<workspace::PublishResult, error::DecapodError> {
    workspace.ownership.verify()?;
    if current_branch(&workspace.path)? != workspace.branch {
        return Err(auto_remediable_validation_error(
            "container_publication_head_mismatch",
            "container HEAD is detached or no longer on the requested branch; no publication was attempted",
            "Agent: preserve all work, return to the requested branch, review its final candidate, then run `decapod validate` and `decapod workspace publish` from the retained workspace.",
        ));
    }
    let publication_base = workspace::resolve_base_branch(&workspace.path, None);
    if publication_base != workspace.base_branch {
        return Err(auto_remediable_validation_error(
            "container_publication_base_mismatch",
            format!(
                "container target '{}' differs from governed publication target '{}'",
                workspace.base_branch, publication_base
            ),
            "Agent: align the repository's configured base with the intended --pr-base, review the accepted target, then run `decapod validate` and `decapod workspace publish` from the retained workspace. Do not publish against a substituted base.",
        ));
    }
    // The common publisher owns exact-candidate readiness, push, remote readback,
    // draft PR creation/reuse and verification. A successful child is not proof.
    let published = workspace::publish_workspace(
        &workspace.path,
        title.map(str::to_owned),
        body.map(str::to_owned),
    )?;
    if !published.pr_verified || published.pr_url.is_none() {
        return Err(error::DecapodError::ValidationError(
            "PUBLICATION_INCOMPLETE: governed branch publication returned without a verified PR. The branch may already be pushed. Inspect the configured remote and publication warnings; retain the workspace and do not report PR creation.".into(),
        ));
    }
    Ok(published)
}

fn workspace_refs(repo: &Path) -> Result<BTreeMap<String, String>, error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["for-each-ref", "--format=%(refname) %(objectname)"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Cannot inspect workspace refs; preserve the workspace".into(),
        ));
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| {
        error::DecapodError::ValidationError(
            "Cannot decode workspace refs; preserve the workspace".into(),
        )
    })?;
    text.lines()
        .map(|line| {
            let (name, oid) = line.split_once(' ').ok_or_else(|| {
                error::DecapodError::ValidationError("Malformed workspace ref inventory".into())
            })?;
            if !name.starts_with("refs/")
                || oid.is_empty()
                || !oid.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(error::DecapodError::ValidationError(
                    "Malformed workspace ref inventory".into(),
                ));
            }
            Ok((name.to_owned(), oid.to_owned()))
        })
        .collect()
}

fn workspace_has_hidden_index_entries(repo: &Path) -> Result<bool, error::DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "-v", "-z"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(error::DecapodError::IoError)?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(
            "Cannot inspect workspace index; preserve the workspace".into(),
        ));
    }
    // Do not clear assume-unchanged/skip-worktree flags or mutate the index.
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .any(|entry| !entry.starts_with(b"H ")))
}

fn cleanup_workspace_clone(
    workspace: &WorkspaceSpec,
    keep_worktree: bool,
    execution_succeeded: bool,
    branch_returned_to_host: bool,
) -> Result<&'static str, error::DecapodError> {
    if keep_worktree {
        return Ok("preserved_by_request");
    }
    if !execution_succeeded {
        return Ok("preserved_failed_execution");
    }
    if !branch_returned_to_host {
        return Ok("preserved_unsynced_branch");
    }
    let ownership = &workspace.ownership;
    ownership.verify()?;
    let inspection_error = |error| {
        auto_remediable_validation_error(
            "container_workspace_status_unavailable",
            format!(
                "workspace preserved at {}: {error}",
                ownership.path().display()
            ),
            "Agent: restore Git access and inspect the retained workspace before explicit pruning.",
        )
    };
    let branch = current_branch(ownership.path()).map_err(inspection_error)?;
    if branch != workspace.branch {
        return Ok("preserved_unexpected_head");
    }
    if workspace_has_hidden_index_entries(ownership.path()).map_err(inspection_error)? {
        return Ok("preserved_hidden_index");
    }
    let expected_ref = format!("refs/heads/{}", workspace.branch);
    if workspace_refs(ownership.path())
        .map_err(inspection_error)?
        .iter()
        .any(|(name, oid)| name != &expected_ref && workspace.initial_refs.get(name) != Some(oid))
    {
        return Ok("preserved_unreturned_refs");
    }
    // Ownership authorizes cleanup of this directory, not destruction of work
    // that Git foldback cannot carry. Reuse the bounded prune safety check.
    let dirty = workspace::worktree_is_dirty(ownership.path()).map_err(|error| {
        auto_remediable_validation_error(
            "container_workspace_status_unavailable",
            format!(
                "workspace preserved at {}: {error}",
                ownership.path().display()
            ),
            "Agent: restore Git access and inspect the retained workspace before explicit pruning.",
        )
    })?;
    if dirty {
        return Ok("preserved_dirty_workspace");
    }
    ownership.verify()?;
    fs::remove_dir_all(ownership.path()).map_err(error::DecapodError::IoError)?;
    Ok("removed")
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PodmanRuntimeInfo {
    rootless: bool,
    cgroup_manager: Option<String>,
    cgroup_version: Option<String>,
    service_is_remote: bool,
}

impl PodmanRuntimeInfo {
    fn is_local_rootless_cgroupfs_v2(&self) -> bool {
        self.rootless
            && !self.service_is_remote
            && self
                .cgroup_manager
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("cgroupfs"))
            && self
                .cgroup_version
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case("v2"))
    }
}

fn parse_podman_info(stdout: &str) -> PodmanRuntimeInfo {
    let mut info = PodmanRuntimeInfo::default();
    let mut in_host = false;
    let mut security_indent: Option<usize> = None;

    for raw_line in stdout.lines() {
        let trimmed_end = raw_line.trim_end();
        let trimmed = trimmed_end.trim_start_matches(' ');
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = trimmed_end.len() - trimmed.len();
        if indent == 0 {
            in_host = trimmed == "host:";
            security_indent = None;
            continue;
        }
        if !in_host {
            continue;
        }
        if let Some(sec_indent) = security_indent
            && indent <= sec_indent
        {
            security_indent = None;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim().trim_matches('"').trim_matches('\'');
        if security_indent.is_some() {
            if key == "rootless" {
                info.rootless = val.eq_ignore_ascii_case("true");
            }
        } else if key == "security" && val.is_empty() {
            security_indent = Some(indent);
        } else if key == "cgroupmanager" && !val.is_empty() {
            info.cgroup_manager = Some(val.to_string());
        } else if key == "cgroupversion" && !val.is_empty() {
            info.cgroup_version = Some(val.to_string());
        } else if key == "serviceisremote" {
            info.service_is_remote = val.eq_ignore_ascii_case("true");
        }
    }

    info
}

fn invalid_cgroup_parent_error(detail: impl AsRef<str>) -> error::DecapodError {
    auto_remediable_validation_error(
        "container_invalid_cgroup_parent",
        format!(
            "Invalid container cgroup parent: {}; no container was started",
            detail.as_ref()
        ),
        "Agent: supply a validated absolute cgroup hierarchy path (e.g. /delegated/decapod, without /sys/fs/cgroup prefix or traversal) or systemd slice name (e.g. decapod.slice) via --cgroup-parent or DECAPOD_CONTAINER_CGROUP_PARENT.",
    )
}

fn is_valid_cgroup_segment(segment: &str) -> bool {
    if segment.is_empty() || segment == "." || segment == ".." {
        return false;
    }
    let mut chars = segment.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphanumeric() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@'))
}

pub fn validate_cgroup_parent(raw: &str) -> Result<String, error::DecapodError> {
    if raw.is_empty() {
        return Err(invalid_cgroup_parent_error("value must not be empty"));
    }
    if raw.len() > MAX_CGROUP_PARENT_LEN {
        return Err(invalid_cgroup_parent_error(format!(
            "value exceeds maximum length of {MAX_CGROUP_PARENT_LEN} bytes"
        )));
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid_cgroup_parent_error(
            "value must not contain whitespace, NUL, or control characters",
        ));
    }
    if raw.starts_with('-') {
        return Err(invalid_cgroup_parent_error("value must not start with '-'"));
    }
    if raw.contains("..") {
        return Err(invalid_cgroup_parent_error(
            "value must not contain parent-directory traversal ('..')",
        ));
    }

    if let Some(stripped) = raw.strip_prefix('/') {
        if raw == "/" {
            return Err(invalid_cgroup_parent_error(
                "root cgroup '/' is not a delegated cgroup parent",
            ));
        }
        if raw.ends_with('/') {
            return Err(invalid_cgroup_parent_error(
                "path must not end with a trailing '/'",
            ));
        }
        if raw == SYS_FS_CGROUP_ROOT || raw.starts_with("/sys/fs/cgroup/") {
            return Err(invalid_cgroup_parent_error(
                "omit the '/sys/fs/cgroup' mount prefix and pass the cgroup hierarchy path (e.g. '/delegated/decapod')",
            ));
        }
        for segment in stripped.split('/') {
            if !is_valid_cgroup_segment(segment) {
                return Err(invalid_cgroup_parent_error(format!(
                    "invalid cgroup path segment '{segment}'"
                )));
            }
        }
        return Ok(raw.to_string());
    }

    if !raw.contains('/')
        && let Some(prefix) = raw.strip_suffix(".slice")
        && !prefix.is_empty()
        && is_valid_cgroup_segment(raw)
    {
        return Ok(raw.to_string());
    }

    Err(invalid_cgroup_parent_error(format!(
        "'{raw}' must be an absolute cgroup hierarchy path (e.g. '/delegated/decapod') or a systemd slice name (e.g. 'decapod.slice')"
    )))
}

fn resolve_explicit_cgroup_parent(
    cli_override: Option<&str>,
) -> Result<Option<String>, error::DecapodError> {
    if let Some(raw) = cli_override {
        return validate_cgroup_parent(raw).map(Some);
    }
    match std::env::var_os(CONTAINER_CGROUP_PARENT_ENV) {
        None => Ok(None),
        Some(raw_os) => {
            let Some(raw) = raw_os.to_str() else {
                return Err(invalid_cgroup_parent_error(format!(
                    "{CONTAINER_CGROUP_PARENT_ENV} must be valid UTF-8"
                )));
            };
            if raw.is_empty() {
                return Ok(None);
            }
            validate_cgroup_parent(raw).map(Some)
        }
    }
}

#[cfg(unix)]
fn is_dir_writable_by_current_user(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_dir() || (meta.permissions().mode() & 0o222 == 0) {
        return false;
    }
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: c_path is a valid NUL-terminated path buffer for the duration of the syscall.
    unsafe { libc::access(c_path.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

#[cfg(not(unix))]
fn is_dir_writable_by_current_user(_path: &Path) -> bool {
    false
}

fn is_valid_delegated_cgroup_v2_dir(cgroup_root: &Path, cgroup_path: &str) -> bool {
    let Some(stripped) = cgroup_path.strip_prefix('/') else {
        return false;
    };
    if validate_cgroup_parent(cgroup_path).is_err() {
        return false;
    }
    let Ok(canon_root) = fs::canonicalize(cgroup_root) else {
        return false;
    };
    let mut current = cgroup_root.to_path_buf();
    for segment in stripped.split('/') {
        current.push(segment);
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if !meta.file_type().is_dir() {
            return false;
        }
    }
    let Ok(canon_dir) = fs::canonicalize(&current) else {
        return false;
    };
    if !canon_dir.starts_with(&canon_root) || canon_dir == canon_root {
        return false;
    }
    if !is_dir_writable_by_current_user(&current) {
        return false;
    }
    let subtree_control = current.join("cgroup.subtree_control");
    let Ok(control_meta) = fs::symlink_metadata(&subtree_control) else {
        return false;
    };
    if !control_meta.file_type().is_file() {
        return false;
    }
    let Ok(controllers_raw) = fs::read_to_string(&subtree_control) else {
        return false;
    };
    let controllers: BTreeSet<&str> = controllers_raw.split_whitespace().collect();
    ["cpu", "memory", "pids"]
        .iter()
        .all(|required| controllers.contains(required))
}

fn detect_delegated_cgroup_v2_parent_from(
    proc_cgroup_path: &Path,
    cgroup_root: &Path,
) -> Option<String> {
    let content = fs::read_to_string(proc_cgroup_path).ok()?;
    let mut candidate = content
        .lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(|raw| raw.trim_end_matches(['\r', '\n']))?;

    while !candidate.is_empty() && candidate != "/" {
        if is_valid_delegated_cgroup_v2_dir(cgroup_root, candidate) {
            return Some(candidate.to_string());
        }
        match candidate.rfind('/') {
            Some(0) | None => break,
            Some(idx) => candidate = &candidate[..idx],
        }
    }
    None
}

fn detect_delegated_cgroup_v2_parent() -> Option<String> {
    detect_delegated_cgroup_v2_parent_from(
        Path::new(PROC_SELF_CGROUP_PATH),
        Path::new(SYS_FS_CGROUP_ROOT),
    )
}

fn resolve_effective_cgroup_parent(
    runtime: &str,
    explicit_cgroup_parent: Option<String>,
    runtime_info_stdout: &str,
) -> Option<String> {
    if explicit_cgroup_parent.is_some() {
        return explicit_cgroup_parent;
    }
    if runtime != "podman" {
        return None;
    }
    let podman_info = parse_podman_info(runtime_info_stdout);
    if !podman_info.is_local_rootless_cgroupfs_v2() {
        return None;
    }
    detect_delegated_cgroup_v2_parent()
}

#[allow(clippy::too_many_arguments)]
fn build_docker_spec(
    runtime: &str,
    repo_root: &Path,
    workspace: &Path,
    image: &str,
    agent: &str,
    user_cmd: &str,
    branch: &str,
    base_branch: &str,
    memory: &str,
    cpus: &str,
    cgroup_parent: Option<&str>,
    task_id: Option<&str>,
    inherit_env: bool,
    local_only: bool,
) -> Result<DockerSpec, error::DecapodError> {
    let is_cloud = crate::core::cloud_workspace::is_cloud_project(repo_root);
    let is_state = crate::core::state_runtime::is_state_project(repo_root);
    let decapod_dir = repo_root.join(".decapod/data");
    if !is_cloud && !is_state {
        crate::core::fs_permissions::ensure_storage_dir(&decapod_dir)
            .map_err(error::DecapodError::IoError)?;
    }
    let decapod_dir_str = decapod_dir
        .to_str()
        .ok_or_else(|| error::DecapodError::PathError("invalid .decapod path".to_string()))?;
    let workspace_str = workspace
        .to_str()
        .ok_or_else(|| error::DecapodError::PathError("invalid repository path".to_string()))?;
    // Nested bind targets live on the workspace volume. Create them as the
    // caller before the engine can create daemon-owned mountpoints there.
    // Preserve the datastore's explicit trusted-group policy for these leaves.
    let workspace_data = workspace.join(".decapod/data");
    if !is_cloud && !is_state {
        crate::core::fs_permissions::ensure_storage_dir(&workspace_data)
            .map_err(error::DecapodError::IoError)?;
    }
    let workspace_decapod_mount = format!("{workspace_str}/.decapod/data");
    let container_name = format!(
        "decapod-agent-{}-{}",
        sanitize_name(agent),
        crate::core::ulid::new_ulid().to_lowercase()
    );
    let mut args = vec![
        "run".to_string(),
        "--rm".to_string(),
        "--name".to_string(),
        container_name.clone(),
        "--label".to_string(),
        "org.decapod.managed=workspace".to_string(),
        "--label".to_string(),
        format!("org.decapod.workspace.path={workspace_str}"),
        "--cap-drop".to_string(),
        "ALL".to_string(),
        "--security-opt".to_string(),
        "no-new-privileges:true".to_string(),
        "--pids-limit".to_string(),
        "512".to_string(),
        "--memory".to_string(),
        memory.to_string(),
        "--cpus".to_string(),
        cpus.to_string(),
    ];
    if let Some(cgroup_parent) = cgroup_parent {
        let validated = validate_cgroup_parent(cgroup_parent)?;
        args.push("--cgroup-parent".to_string());
        args.push(validated);
    }
    args.extend([
        "--tmpfs".to_string(),
        "/tmp:rw,noexec,nosuid,size=256m".to_string(),
        "-e".to_string(),
        "DECAPOD_CONTAINER=1".to_string(),
        "-e".to_string(),
        format!("DECAPOD_AGENT_ID={}", agent),
        "-e".to_string(),
        format!("DECAPOD_TASK_ID={}", task_id.unwrap_or("")),
        "-e".to_string(),
        format!("DECAPOD_BRANCH={}", branch),
        "-e".to_string(),
        format!("DECAPOD_BASE_BRANCH={}", base_branch),
        "-e".to_string(),
        "DECAPOD_PUSH=0".to_string(),
        "-e".to_string(),
        "DECAPOD_PR=0".to_string(),
        "-e".to_string(),
        format!("DECAPOD_WORKSPACE={}", workspace_str),
        "-e".to_string(),
        format!("DECAPOD_WORKSPACE_IMAGE={}", image),
        "-e".to_string(),
        "DECAPOD_CONTAINER=1".to_string(),
        "-v".to_string(),
        format!("{}:{}", workspace_str, workspace_str),
        "-w".to_string(),
        workspace_str.to_string(),
    ]);
    if is_cloud {
        // Preserve Cloud backend selection even if host environment sets DATASTORE=sqlite.
        args.push("-e".to_string());
        args.push("DATASTORE=supabase".to_string());
    } else if is_state {
        let state_target = crate::core::state_runtime::resolve_target_for_project(repo_root)?;
        let state_repo_str = state_target.local_state_dir.to_str().ok_or_else(|| {
            error::DecapodError::PathError("invalid sidecar state repository path".to_string())
        })?;
        args.extend([
            "-e".to_string(),
            "DECAPOD_LOCAL_ONLY=1".to_string(),
            "-v".to_string(),
            format!("{state_repo_str}:{state_repo_str}"),
        ]);
        if decapod_dir.is_dir() {
            args.extend([
                "-v".to_string(),
                format!("{}:{}", decapod_dir_str, workspace_decapod_mount),
                "-v".to_string(),
                format!("{decapod_dir_str}:{decapod_dir_str}"),
            ]);
        }
    } else {
        args.extend([
            "-e".to_string(),
            "DECAPOD_LOCAL_ONLY=1".to_string(),
            "-v".to_string(),
            format!("{}:{}", decapod_dir_str, workspace_decapod_mount),
            // Canonical datastore resolution uses the host-root path. Expose that
            // alias too, without sharing the host's tracked governance or config.
            "-v".to_string(),
            format!("{decapod_dir_str}:{decapod_dir_str}"),
        ]);
    }

    // Host-root runtime lookups must still see the branch's generated state.
    // This aliases the workspace volume, never the host's tracked specs.
    let workspace_managed = workspace.join(".decapod/managed");
    crate::core::fs_permissions::ensure_private_dir(&workspace_managed)
        .map_err(error::DecapodError::IoError)?;
    args.push("-v".into());
    args.push(format!(
        "{}:{}",
        workspace_managed.display(),
        repo_root.join(".decapod/managed").display()
    ));

    if !is_cloud && !is_state {
        // The applied migration ledger is authoritative for this shared database.
        // Share its directory (atomic renames remain supported), not tracked specs.
        let migrations = repo_root.join(".decapod/managed/migrations");
        crate::core::fs_permissions::ensure_storage_dir(&migrations)
            .map_err(error::DecapodError::IoError)?;
        let workspace_migrations = workspace_managed.join("migrations");
        crate::core::fs_permissions::ensure_storage_dir(&workspace_migrations)
            .map_err(error::DecapodError::IoError)?;
        for target in [migrations.clone(), workspace_migrations] {
            args.push("-v".into());
            args.push(format!("{}:{}", migrations.display(), target.display()));
        }
    }

    // Shared datastore policy remains owned by the host project, not editable
    // branch copies. Only these existing configuration files are exposed, read-only.
    for relative in [".decapod/config.toml", ".decapod/OVERRIDE.md"] {
        let path = repo_root.join(relative);
        if path.is_file() {
            let path = path.to_str().ok_or_else(|| {
                error::DecapodError::PathError("invalid project policy path".into())
            })?;
            args.push("-v".into());
            args.push(format!("{path}:{path}:ro"));
        }
    }

    if inherit_env {
        for (k, v) in inherited_env_vars() {
            if is_cloud
                && matches!(
                    k.as_str(),
                    "DATASTORE" | "DATASTORE_ROUTE" | "DATASTORE_TOKEN"
                )
            {
                continue;
            }
            args.push("-e".to_string());
            args.push(format!("{k}={v}"));
        }
    }
    args.push("-e".to_string());
    args.push("HOME=/tmp/decapod-home".to_string());
    args.push("-e".to_string());
    args.push("GIT_CONFIG_GLOBAL=/tmp/decapod-home/.gitconfig".to_string());

    if runtime == "docker"
        && env_bool("DECAPOD_CONTAINER_MAP_HOST_USER", true)
        && let Some((uid, gid)) = current_uid_gid()
    {
        args.push("--user".to_string());
        args.push(format!("{uid}:{gid}"));
    }

    if runtime != "docker" && runtime != "podman" {
        return Err(error::DecapodError::ValidationError(format!(
            "Unsupported container runtime '{runtime}'"
        )));
    }

    args.push(image.to_string());
    args.push("/bin/sh".to_string());
    args.push("-c".to_string());
    args.push(build_container_script(
        user_cmd,
        branch,
        base_branch,
        local_only,
    ));
    if env_bool("DECAPOD_CONTAINER_DEBUG", false) {
        eprintln!("debug: container args={}", args.join(" "));
    }

    Ok(DockerSpec {
        args,
        container_name,
    })
}

fn inherited_env_vars() -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();
    for (k, v) in std::env::vars() {
        if k == "PATH"
            || k.starts_with("BASH_FUNC_")
            || crate::core::container_signer::is_secret_env_key(&k)
        {
            continue;
        }
        vars.insert(k, v);
    }
    vars
}

fn prepare_container_signer_server(
    repo_root: &Path,
    workspace: &Path,
    runtime: &str,
    invocation: &str,
    spec: &mut DockerSpec,
) -> Result<Option<crate::core::container_signer::HostContainerSignerServer>, error::DecapodError> {
    let Ok(config) = crate::cli::DecapodProjectConfig::load(repo_root) else {
        return Ok(None);
    };
    let is_cloud = crate::core::cloud_workspace::is_cloud_project(repo_root);
    let creds = &config.workspace.credentials;
    let enabled = is_cloud
        || creds
            .propodus_cloud
            .as_deref()
            .is_some_and(|v| v == "signer-broker" || v == "propodus-token");
    if !enabled {
        return Ok(None);
    }
    let origin = crate::core::cloud_client::selected_origin().unwrap_or_default();
    let identity = crate::core::repo_identity::resolve_repository_identity(repo_root).ok();
    let repo_id = identity
        .as_ref()
        .map(|id| id.canonical_name.clone())
        .unwrap_or_default();
    if origin.is_empty() || repo_id.is_empty() {
        return Ok(None);
    }
    let cloud_record = if is_cloud
        && let Ok(custody_store) = crate::core::cloud_workspace::CloudCustodyStore::machine()
        && let Ok(Some(record)) = custody_store.load(repo_root, workspace)
    {
        if let Some(bound_repo) = record.repository.as_deref()
            && bound_repo != repo_id
        {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_CUSTODY_PROJECT_MISMATCH: container custody record belongs to repository '{}' rather than '{}'",
                bound_repo, repo_id
            )));
        }
        Some((custody_store, record))
    } else {
        None
    };
    let signer_scope = cloud_record
        .as_ref()
        .map(|(_, record)| record.project_id.clone())
        .unwrap_or_else(|| repo_id.clone());
    let key_store =
        crate::core::cloud_dpop::DeviceKeyStore::for_project(&origin, &signer_scope, repo_root)
            .ok();
    let sock_name = format!(
        "signer-{}.sock",
        crate::core::ulid::new_ulid().to_lowercase()
    );
    let data_dir = repo_root.join(".decapod/data");
    let sock_path = if !is_cloud && data_dir.is_dir() {
        crate::core::local_socket::path(&data_dir, &sock_name)
            .map_err(error::DecapodError::IoError)?
    } else {
        std::env::temp_dir()
            .join("decapod-container-signer")
            .join(&sock_name)
    };
    let agent = crate::current_agent_id();
    let policy = crate::core::container_signer::ContainerSignerPolicy {
        allowed_repository: signer_scope.clone(),
        allowed_origin: origin,
        allowed_agent_id: agent,
        credentials: creds.clone(),
        session_expires_at: 0,
        revoked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        device_key_store: key_store,
        access_token_digest: None,
    };

    let mut relay: Option<
        std::sync::Arc<dyn crate::core::container_signer::ContainerCloudRelayHandler>,
    > = None;
    let mut handoff_envs: Vec<String> = Vec::new();
    if let Some((custody_store, mut record)) = cloud_record
        && let Some(id) = identity
    {
        record.repository = Some(id.canonical_name.clone());
        record.container_expected = true;
        record.container_runtime = Some(runtime.to_string());
        record.container_name = Some(spec.container_name.clone());
        record.invocation_id = Some(invocation.to_string());
        let _ = custody_store.save(repo_root, &record);

        let admission = std::sync::Arc::new(
            crate::core::cloud_workspace::RuntimeContainerAdmissionVerifier {
                main_root: repo_root.to_path_buf(),
                runtime: runtime.to_string(),
                container_name: spec.container_name.clone(),
                expected_container_id: None,
            },
        );
        let executor =
            std::sync::Arc::new(crate::core::cloud_workspace::LiveHostCloudRelayExecutor {
                project_root: repo_root.to_path_buf(),
                identity: id.clone(),
                expected_project_id: Some(record.project_id.clone()),
            });
        relay = Some(std::sync::Arc::new(
            crate::core::cloud_workspace::HostCloudRelayHandler {
                project_id: record.project_id.clone(),
                repository: Some(id.canonical_name.clone()),
                workspace_id: record.workspace_id.clone(),
                worktree_path: workspace
                    .canonicalize()
                    .unwrap_or_else(|_| workspace.to_path_buf()),
                task_id: record.task_id.clone(),
                custody_id: record.custody_id.clone(),
                invocation_id: invocation.to_string(),
                admission: Some(admission),
                executor,
            },
        ));
        for (k, v) in crate::core::cloud_workspace::cloud_container_env_handoff(&record, None) {
            handoff_envs.push("-e".to_string());
            handoff_envs.push(format!("{k}={v}"));
        }
    }

    let server = crate::core::container_signer::HostContainerSignerServer::bind_with_relay(
        &sock_path, policy, relay,
    )?;
    // Canonicalize the parent directory so symlinks like `/tmp -> /private/tmp`
    // on macOS resolve to the VM-shared path (`/private/tmp/...`) for Podman/Docker.
    let host_sock_path = server
        .socket_path()
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| server.socket_path().file_name().map(|f| p.join(f)))
        .unwrap_or_else(|| server.socket_path().to_path_buf());
    let sock_str = host_sock_path.to_string_lossy().to_string();
    // Bind-mount the dedicated private socket directory rather than the raw socket
    // inode when available: macOS Podman virtio-fs rejects `statfs()` on individual
    // Unix socket files (`EOPNOTSUPP`) while allowing directory bind mounts.
    let mount_path = host_sock_path
        .parent()
        .filter(|p| *p != Path::new("/tmp") && *p != Path::new("/private/tmp"))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| sock_str.clone());
    // `build_docker_spec` appends `[image, "/bin/sh", "-c", script]` (4 items);
    // runtime `-v`/`-e` flags must be spliced immediately before `image`.
    let insert_idx = spec.args.len().saturating_sub(4);
    let mut spliced = vec![
        "-v".to_string(),
        format!("{mount_path}:{mount_path}"),
        "-e".to_string(),
        format!("DECAPOD_CONTAINER_SIGNER_SOCKET={sock_str}"),
        "-e".to_string(),
        format!("DECAPOD_CONTAINER_SIGNER_REPO={signer_scope}"),
    ];
    spliced.extend(handoff_envs);
    spec.args.splice(insert_idx..insert_idx, spliced);
    Ok(Some(server))
}

#[allow(clippy::too_many_arguments)]
fn build_container_script(
    user_cmd: &str,
    branch: &str,
    base_branch: &str,
    local_only: bool,
) -> String {
    let mut script = String::from(include_str!("container/startup.sh"));
    let local_head_ref = shell_escape(&format!("refs/heads/{base_branch}"));
    let remote_head_ref = shell_escape(&format!("refs/remotes/origin/{base_branch}"));
    let base_branch_escaped = shell_escape(base_branch);
    let branch_escaped = shell_escape(branch);
    script.push_str(&format!(
        "if [ \"$(git_safe branch --show-current)\" = {branch_escaped} ]; then\n\
           : # Preserve the creator's captured base and branch-local journal.\n\
         elif git_safe show-ref --verify --quiet {local_head_ref}; then\n\
           git_safe checkout -B {branch_escaped} {base_branch_escaped}\n\
         elif git_safe show-ref --verify --quiet {remote_head_ref}; then\n\
           git_safe checkout -B {branch_escaped} origin/{base_branch_escaped}\n\
         else\n\
           git_safe checkout -B {branch_escaped}\n\
         fi\n",
    ));
    script.push_str(user_cmd);
    script.push('\n');
    script.push_str(
        "__decapod_cmd_status=$?\nif [ \"$__decapod_cmd_status\" -ne 0 ]; then\n  exit \"$__decapod_cmd_status\"\nfi\n",
    );

    script.push_str(
        "if [ -n \"$(git_safe status --porcelain)\" ]; then\n  git_safe add -A || exit $?\n  decapod govern artifacts checkpoint --id \"container-$(git_safe rev-parse HEAD)\" --summary \"Capture branch-local container work and governance\" || exit $?\n  git_safe add .decapod/governance.json || exit $?\n  git_safe commit -m \"chore: automated container updates\" || exit $?\nfi\n",
    );
    if !local_only {
        script.push_str(include_str!("container/host-control-plane.sh"));
    }

    script
}

fn shell_escape(s: &str) -> String {
    let escaped = s.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

fn sanitize_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn sanitize_branch_component(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

fn default_branch_name(agent: &str, task_id: Option<&str>) -> String {
    let suffix = task_id
        .map(sanitize_branch_component)
        .unwrap_or_else(|| crate::core::ulid::new_ulid().to_lowercase());
    format!("agent/{}/{}", sanitize_branch_component(agent), suffix)
}

fn env_bool(name: &str, default_value: bool) -> bool {
    match std::env::var(name) {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default_value,
    }
}

pub fn schema() -> serde_json::Value {
    let dockerfile_component = dockerfile_template_schema_component();
    json!({
        "name": "container",
        "version": "0.2.0",
        "description": "Ephemeral containerized agent execution with isolated local clone workspaces and host-branch foldback",
        "commands": [
            { "name": "run", "parameters": ["agent", "cmd", "branch", "task_id", "push", "pr", "pr_base", "pr_title", "pr_body", "image_profile", "image", "timeout_seconds", "memory", "cpus", "cgroup_parent", "repo", "keep_worktree", "inherit_env", "local_only"] }
        ],
        "cgroup_parent_env": CONTAINER_CGROUP_PARENT_ENV,
        "profiles": {
            "debian-slim": "rust:1.96.1",
            "alpine": "local build from .decapod/managed/Dockerfile.decapod (Decapod workspace seed + detected project dependencies + current decapod binary)"
        },
        "components": {
            "dockerfile_template": dockerfile_component
        },
        "safety_defaults": {
            "rm": true,
            "cap_drop": "ALL",
            "no_new_privileges": true,
            "pids_limit": 512,
            "tmpfs_tmp": true
        }
    })
}
#[cfg(test)]
#[path = "../../../tests/unit/plugins/container_tests.rs"]
pub(crate) mod tests;
