//! Workspace management with Git Worktree and Docker isolation
//!
//! Provides repository isolation primitives:
//! - git worktree status and provisioning
//! - protected-branch safeguards
//! - optional containerized execution for reproducible builds

use crate::core::bounded_process::{
    BUILD_TIMEOUT, BoundedCommand, CONTROL_TIMEOUT, Cancellation, ProcessLimits, Termination,
};
use crate::core::container_runtime;
use crate::core::db;
use crate::core::db_maintenance::{self, CapabilityDecision, DbMaintenanceCapability};
use crate::core::entrypoint_integrity;
use crate::core::error::DecapodError;
use crate::core::path_policy;
use crate::core::project_specs;
use crate::core::research_claims;
use crate::core::rpc::{AllowedOp, Blocker, BlockerKind};
use crate::core::todo;
use crate::core::trajectory;
use crate::core::workunit::{self, WorkUnitStatus};
use crate::plan_governance;
use crate::plugins::container;
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

#[path = "workspace_publication.rs"]
mod publication;

pub(crate) fn is_governance_only_path(path: &str) -> bool {
    publication::is_governance_only_path(path)
}

/// Workspace status information
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceStatus {
    /// Whether workspace is valid for work
    pub can_work: bool,
    /// Git workspace context
    pub git: GitStatus,
    /// Docker container context
    pub container: ContainerStatus,
    /// Blockers preventing work
    pub blockers: Vec<Blocker>,
    /// Required actions before working
    pub required_actions: Vec<String>,
    /// Dirty source files are retained in place; workspaces use committed Git objects only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_isolation: Option<RootIsolation>,
    /// Bounded credential capability status for container workspaces (#1066).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<crate::core::container_signer::WorkspaceCredentialsReport>,
    /// Ownership kind for an admitted isolated workspace:
    /// `"decapod_managed"` or `"externally_provisioned"` (#2215).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ownership_kind: Option<String>,
    /// Observational container snapshot policy blocker when `[custody] isolation = "container"`
    /// is configured on a local backend without canonical `db.backup` authority (#2671).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_snapshot_blocker: Option<Blocker>,
}

/// Read-only source inventory shared by status and workspace creation.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RootIsolation {
    pub strategy: String,
    pub source_root: PathBuf,
    pub files: Vec<crate::core::dirty_classification::DirtyFile>,
}

fn root_isolation(repo_root: &Path) -> Result<RootIsolation, DecapodError> {
    Ok(RootIsolation {
        strategy: "committed_base_only_preserve_source".to_string(),
        source_root: repo_root.to_path_buf(),
        files: crate::core::dirty_classification::classify_isolation(repo_root)
            .map_err(DecapodError::IoError)?,
    })
}

/// Git status
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GitStatus {
    /// Current branch name
    pub current_branch: String,
    /// Whether branch is protected
    pub is_protected: bool,
    /// Whether in git worktree
    pub in_worktree: bool,
    /// Worktree path (if in worktree)
    pub worktree_path: Option<PathBuf>,
    /// Whether this is the main repository checkout
    pub is_main_repo: bool,
    /// Has local modifications
    pub has_local_mods: bool,
}

/// The single tracked governance authority required for every published PR.
/// Logical sections are validated independently; authored commits are covered by
/// cumulative current-PR checkpoints, not by duplicated physical artifacts.
pub const REQUIRED_PR_GOVERNANCE_ARTIFACTS: &[&str] =
    &[crate::core::governance_document::GOVERNANCE_PATH];

/// Container/Docker status
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContainerStatus {
    /// Whether running inside a Docker container
    pub in_container: bool,
    /// Container ID (if in container)
    pub container_id: Option<String>,
    /// Container image name
    pub image: Option<String>,
    /// Whether Docker is available on host
    pub docker_available: bool,
}

/// Workspace configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspaceConfig {
    /// Git branch name
    pub branch: Option<String>,
    /// Whether to use container
    pub use_container: bool,
    /// Base image for container (if use_container is true)
    pub base_image: Option<String>,
    /// Repository base branch used when creating the worktree.
    #[serde(default)]
    pub base_branch: Option<String>,
}

#[derive(Debug, Clone)]
struct AssignedTodoRef {
    id: String,
    hash: String,
}

/// Protected branch patterns
const PROTECTED_PATTERNS: &[&str] = &[
    "main",
    "master",
    "production",
    "stable",
    "release/*",
    "hotfix/*",
];

/// Prune stale git worktree metadata and remove stale worktree sections from .git/config.
///
/// This is a best-effort maintenance operation to keep worktree state healthy after
/// merged PRs, deleted branches, or manually removed worktree directories.
/// Returns the number of stale `worktree.<name>` sections removed from `.git/config`.
pub fn prune_stale_worktree_config(repo_root: &Path) -> Result<usize, DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let dir = main_repo.to_str().unwrap_or(".");

    // 1) Let git clean known stale admin entries first.
    let prune_output = Command::new("git")
        .args(["-C", dir, "worktree", "prune", "--expire", "now"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !prune_output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed to prune worktrees: {}",
            String::from_utf8_lossy(&prune_output.stderr)
        )));
    }

    let config_path = main_repo.join(".git").join("config");
    if !config_path.exists() {
        return Ok(0);
    }

    let registered_paths = registered_worktree_paths(&main_repo)?;
    let keys_output = Command::new("git")
        .args([
            "-C",
            dir,
            "config",
            "--file",
            config_path.to_str().unwrap_or(".git/config"),
            "--name-only",
            "--get-regexp",
            r"^worktree\..*\.path$",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    // No worktree sections to process.
    if !keys_output.status.success() && keys_output.stdout.is_empty() {
        return Ok(0);
    }

    let mut removed = 0usize;
    for key in String::from_utf8_lossy(&keys_output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let Some(section_name) = key.strip_suffix(".path") else {
            continue;
        };
        let value_output = Command::new("git")
            .args([
                "-C",
                dir,
                "config",
                "--file",
                config_path.to_str().unwrap_or(".git/config"),
                "--get",
                key,
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if !value_output.status.success() {
            continue;
        }
        let raw_path = String::from_utf8_lossy(&value_output.stdout)
            .trim()
            .to_string();
        if raw_path.is_empty() {
            continue;
        }
        let candidate = resolve_worktree_candidate_path(&main_repo, &raw_path);
        let normalized = normalize_path_for_compare(&candidate);
        let is_stale = !candidate.exists() || !registered_paths.contains(&normalized);
        if !is_stale {
            continue;
        }

        let remove_output = Command::new("git")
            .args([
                "-C",
                dir,
                "config",
                "--file",
                config_path.to_str().unwrap_or(".git/config"),
                "--remove-section",
                section_name,
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if remove_output.status.success() {
            removed += 1;
        }
    }

    Ok(removed)
}

/// Result of explicitly attaching an externally provisioned Git worktree into
/// Decapod authoring custody (#2215).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ExternalWorkspaceAttachReport {
    pub binding: todo::AuthoringBindingInfo,
    pub workspace: WorkspaceStatus,
}

/// Result of detaching an externally provisioned Git worktree from Decapod
/// authoring custody without altering or deleting the underlying checkout (#2215).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ExternalWorkspaceDetachReport {
    pub detached: bool,
    pub worktree_path: PathBuf,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ownership_kind: Option<String>,
    pub worktree_preserved: bool,
}

fn git_checkout_root(invocation_dir: &Path) -> Option<PathBuf> {
    canonical_dir(invocation_dir).and_then(|directory| {
        // An unreadable Git marker must not fall through to an enclosing checkout.
        directory
            .ancestors()
            .find(|ancestor| {
                !matches!(
                    ancestor.join(".git").symlink_metadata(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound
                )
            })
            .map(Path::to_path_buf)
    })
}

/// Get workspace status using the ambient CLI actor boundary (`DECAPOD_AGENT_ID`).
pub fn get_workspace_status(invocation_dir: &Path) -> Result<WorkspaceStatus, DecapodError> {
    get_workspace_status_for_actor(invocation_dir, &crate::current_agent_id())
}

/// Get workspace status for an explicit caller actor without consulting process-global
/// `DECAPOD_AGENT_ID`. Native library and RPC paths MUST use this with an explicit
/// verified actor (or `"unknown"` for unauthenticated discovery).
pub fn get_workspace_status_for_actor(
    invocation_dir: &Path,
    agent_id: &str,
) -> Result<WorkspaceStatus, DecapodError> {
    let symlink_aliased = has_symlink_alias(invocation_dir);
    let checkout_root = git_checkout_root(invocation_dir);
    let repo_root = checkout_root.as_deref().unwrap_or(invocation_dir);
    let mut git = check_git_status_at_root(repo_root)?;
    if symlink_aliased {
        git.is_main_repo = true;
    }
    let container = check_container_status(repo_root)?;
    let ownership_kind = if symlink_aliased {
        None
    } else if is_canonical_decapod_workspace_path(repo_root) {
        Some(todo::OWNERSHIP_KIND_DECAPOD_MANAGED.to_string())
    } else if has_verified_external_authoring_binding(repo_root) {
        Some(todo::OWNERSHIP_KIND_EXTERNALLY_PROVISIONED.to_string())
    } else {
        None
    };

    let mut blockers = vec![];
    let mut required_actions = vec![];

    // Mandate: Must not work on protected branch
    if git.is_protected {
        blockers.push(Blocker {
            kind: BlockerKind::ProtectedBranch,
            message: format!("Currently on protected branch '{}'. Decapod prohibits implementation work on protected refs.", git.current_branch),
            resolve_hint: "Run `decapod todo claim --id <task-id>` then `decapod workspace ensure` to create a todo-scoped isolated worktree.".to_string(),
        });
        required_actions
            .push("Run `decapod workspace ensure` and cd into the created worktree".to_string());
    }

    // Mandate: Should use worktree for isolation
    if git.is_main_repo && !git.is_protected {
        if symlink_aliased {
            blockers.push(Blocker {
                kind: BlockerKind::WorkspaceRequired,
                message: "AUTHORING_CHECKOUT_UNVERIFIED: symlink-aliased checkout path is refused.".to_string(),
                resolve_hint: "Enter the canonical Git worktree path directly (never via a symlink alias) and rerun.".to_string(),
            });
            required_actions
                .push("Enter the canonical Git worktree path without symlink aliases".to_string());
        } else if git.in_worktree {
            blockers.push(Blocker {
                kind: BlockerKind::WorkspaceRequired,
                message: "Unattached external Git worktree detected. Externally provisioned worktrees grant zero governance authority until explicitly attached to an actively claimed task.".to_string(),
                resolve_hint: "Run `decapod todo claim --id <task-id>` then `decapod workspace attach --task-id <task-id>` (or provision a Decapod-managed worktree with `decapod workspace ensure`).".to_string(),
            });
            required_actions.push(
                "Run `decapod workspace attach --task-id <task-id>` or `decapod workspace ensure`"
                    .to_string(),
            );
        } else {
            blockers.push(Blocker {
                kind: BlockerKind::WorkspaceRequired,
                message: "Currently in the main repository checkout. Agentic work MUST be done in an isolated worktree to prevent disrupting the human user's environment.".to_string(),
                resolve_hint: "Run `decapod workspace ensure` and cd into the created worktree.".to_string(),
            });
            required_actions.push(
                "Run `decapod workspace ensure` and cd into the created worktree".to_string(),
            );
        }
    }

    let mut can_work =
        !symlink_aliased && git.in_worktree && !git.is_main_repo && !git.is_protected;
    if !git.in_worktree && !git.is_main_repo && !git.is_protected {
        blockers.push(Blocker {
            kind: BlockerKind::WorkspaceRequired,
            message: "AUTHORING_CHECKOUT_UNVERIFIED: current directory is not a registered Git worktree.".to_string(),
            resolve_hint: "Enter an initialized Decapod repository and run `decapod workspace ensure` to bind an isolated worktree.".to_string(),
        });
        required_actions
            .push("Run `decapod workspace ensure` from the initialized repository".to_string());
    }
    if can_work && is_admitted_isolated_workspace(repo_root) {
        match get_main_repo_root(repo_root) {
            Ok(main) => {
                if let Err(reason) =
                    todo::check_authoring(&main.join(".decapod/data"), repo_root, agent_id, false)
                {
                    can_work = false;
                    let msg = reason.to_string();
                    let mut historical_completion_action: Option<String> = None;
                    let resolve_hint = if msg.contains("AUTHORING_READ_CONTENTION") {
                        "Retry workspace status when the Local datastore becomes available."
                            .to_string()
                    } else if msg.contains(OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER) {
                        format!(
                            "Checkout observation timed out under VirtioFS or ambient host load (not confirmed checkout drift). Reclaim stale merged worktrees with `decapod workspace prune-merged` or raise `{OBSERVE_CHECKOUT_TIMEOUT_ENV}` (up to {MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS}s) and retry."
                        )
                    } else if msg.contains("AUTHORING_PROFILE_UNSUPPORTED") {
                        "Cloud task profiles do not infer host checkout bindings; switch to a local task custody profile or run read-only cloud inspection.".to_string()
                    } else if msg.contains("AUTHORING_ACTOR_REQUIRED") {
                        let data_root = main.join(".decapod/data");
                        if let Ok(Some(binding)) =
                            todo::lookup_authoring_binding(&data_root, repo_root)
                            && !binding.task_id.trim().is_empty()
                            && !todo::is_missing_or_unknown_actor(&binding.agent_id)
                        {
                            format!(
                                "Recorded worktree custody is task `{}` owned by `{}`. Verify custody and export `DECAPOD_AGENT_ID='{}'`, then rerun or run `decapod workspace attach --task-id {}`.",
                                binding.task_id,
                                binding.agent_id,
                                binding.agent_id,
                                binding.task_id
                            )
                        } else {
                            "Set explicit agent identity (`DECAPOD_AGENT_ID`) matching the task lease owner, then run `decapod workspace ensure` or `decapod workspace attach --task-id <task-id>`.".to_string()
                        }
                    } else if msg.contains("AUTHORING_EVIDENCE_UNAVAILABLE") {
                        "Canonical `.decapod/data` task custody evidence is unavailable; verify main repository initialization before authoring.".to_string()
                    } else if msg.contains("AUTHORING_CHECKOUT_OCCUPIED")
                        || msg.contains("AUTHORING_TASK_ALREADY_BOUND")
                    {
                        "Checkout/task binding is already occupied by active custody; create a distinct task-scoped worktree with `decapod workspace ensure`, use a disjoint external worktree, or retire the prior lease first.".to_string()
                    } else if msg.contains("AUTHORING_CUSTODY_STALE") {
                        let data_root = main.join(".decapod/data");
                        let store = crate::core::store::Store {
                            kind: crate::core::store::StoreKind::Repo,
                            root: data_root.clone(),
                        };
                        let bound_task = todo::lookup_authoring_binding(&data_root, repo_root)
                            .ok()
                            .flatten()
                            .map(|binding| binding.task_id);
                        if let Some(task_id) = bound_task.as_deref()
                            && let Some(sha) =
                                crate::core::validation_history::latest_integrated_candidate_for_task(
                                    repo_root, &store, task_id,
                                )
                        {
                            historical_completion_action = Some(format!(
                                "Run `decapod todo done --id {task_id} --validated --commit {sha}` to complete the integrated validated task"
                            ));
                            format!(
                                "Active exclusive lease custody expired, and passed historical validation already exists for integrated candidate {sha}; complete the task with `decapod todo done --id {task_id} --validated --commit {sha}` instead of re-claiming or renewing."
                            )
                        } else if let Some(task_id) = bound_task.as_deref()
                            && let Some(sha) =
                                crate::core::validation_history::latest_candidate_for_task(
                                    &store, task_id,
                                )
                        {
                            format!(
                                "Active exclusive lease custody is missing or expired; if validated candidate {sha} has already merged into the accepted branch, complete the task with `decapod todo done --id {task_id} --validated --commit {sha}` instead of renewing. Otherwise run `decapod todo claim --id {task_id}` (or `todo renew`) and then `decapod workspace ensure` or `decapod workspace attach --task-id {task_id}`."
                            )
                        } else {
                            "Active exclusive lease custody is missing or expired; if a passed historical validation record already exists for an integrated candidate, complete it with `decapod todo done --id <task-id> --validated --commit <sha>`. Otherwise run `decapod todo claim --id <task-id>` (or `todo renew`) and then `decapod workspace ensure` or `decapod workspace attach --task-id <task-id>`.".to_string()
                        }
                    } else {
                        "Inspect current task/actor/lease and run `decapod workspace ensure` (or `decapod workspace attach --task-id <task-id>`) to verify and bind this checkout; a claim alone does not admit authoring.".to_string()
                    };
                    blockers.push(Blocker {
                        kind: BlockerKind::WorkspaceRequired,
                        message: msg,
                        resolve_hint,
                    });
                    required_actions.push(historical_completion_action.unwrap_or_else(|| {
                        "Verify active task lease custody and run `decapod workspace ensure` or `decapod workspace attach --task-id <task-id>`"
                            .to_string()
                    }));
                }
            }
            Err(reason) => {
                can_work = false;
                blockers.push(Blocker {
                    kind: BlockerKind::WorkspaceRequired,
                    message: format!(
                        "AUTHORING_EVIDENCE_UNAVAILABLE: could not resolve main repository root: {reason}"
                    ),
                    resolve_hint: "Verify the linked Git worktree metadata and rerun `decapod workspace ensure`.".to_string(),
                });
                required_actions.push(
                    "Repair or recreate the linked Git worktree with `decapod workspace ensure`"
                        .to_string(),
                );
            }
        }
    }
    let root_isolation = git
        .is_main_repo
        .then(|| root_isolation(repo_root))
        .transpose()?;
    if let Ok(cfg) = crate::cli::DecapodProjectConfig::load(repo_root)
        && cfg.repo.effective_backend().is_cloud()
        && !crate::core::cloud_workspace::is_container_relay_active()
        && !crate::core::cloud_client::local_session_ready_for_workspace(repo_root).unwrap_or(false)
    {
        can_work = false;
        if let Some(protected_branch) = blockers
            .iter_mut()
            .find(|blocker| blocker.kind == BlockerKind::ProtectedBranch)
        {
            protected_branch.resolve_hint =
                "After signing in to Darkmatter, create a task-scoped isolated worktree."
                    .to_string();
        }
        blockers.insert(0, Blocker {
            kind: BlockerKind::CloudAuthRequired,
            message: "Darkmatter authentication is required before governed Cloud operations can run in this repository.".to_string(),
            resolve_hint: "Run `decapod cloud login` to sign in and confirm Darkmatter access for this repository.".to_string(),
        });
        required_actions.insert(
            0,
            "Run `decapod cloud login` to authenticate Darkmatter access".to_string(),
        );
    }
    let credentials = resolve_workspace_credentials_report(repo_root, agent_id);
    let container_snapshot_blocker = if container.in_container {
        None
    } else {
        container_custody_snapshot_blocker(repo_root)
    };

    Ok(WorkspaceStatus {
        can_work,
        git,
        container,
        blockers,
        required_actions,
        root_isolation,
        credentials,
        ownership_kind,
        container_snapshot_blocker,
    })
}

pub(crate) fn observe_pr_for_diagnostic(
    repo: &Path,
    slug: &str,
    number: u64,
) -> Result<serde_json::Value, DecapodError> {
    publication::diagnostic_read_pr(repo, slug, number)
}

fn resolve_workspace_credentials_report(
    repo_root: &Path,
    agent_id: &str,
) -> Option<crate::core::container_signer::WorkspaceCredentialsReport> {
    let config = crate::cli::DecapodProjectConfig::load(repo_root).ok()?;
    let creds = &config.workspace.credentials;
    if creds.is_default() && !config.repo.effective_backend().is_cloud() {
        return None;
    }
    let origin = crate::core::cloud_client::selected_origin().unwrap_or_default();
    let repo_id = crate::core::repo_identity::resolve_repository_identity(repo_root)
        .map(|id| id.canonical_name)
        .unwrap_or_default();
    let device_key_store = if !origin.is_empty() && !repo_id.is_empty() {
        crate::core::cloud_dpop::DeviceKeyStore::for_project(&origin, &repo_id, repo_root).ok()
    } else {
        None
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let policy = crate::core::container_signer::ContainerSignerPolicy {
        allowed_repository: repo_id,
        allowed_origin: origin,
        allowed_agent_id: agent_id.to_string(),
        credentials: creds.clone(),
        session_expires_at: 0,
        revoked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        device_key_store,
        access_token_digest: None,
    };
    Some(policy.evaluate_report(now_secs))
}

pub(crate) fn check_git_status(invocation_dir: &Path) -> Result<GitStatus, DecapodError> {
    let checkout_root = git_checkout_root(invocation_dir);
    check_git_status_at_root(checkout_root.as_deref().unwrap_or(invocation_dir))
}

fn check_git_status_at_root(repo_root: &Path) -> Result<GitStatus, DecapodError> {
    if !repo_root.join(".git").exists() {
        return Ok(GitStatus {
            current_branch: "none".to_string(),
            is_protected: false,
            in_worktree: false,
            worktree_path: None,
            is_main_repo: false,
            has_local_mods: false,
        });
    }

    let current_branch = get_current_branch(repo_root)?;
    let is_protected = is_branch_protected(&current_branch);
    let in_worktree = is_worktree(repo_root)?;
    let has_local_mods = has_local_modifications(repo_root)?;

    // Identity is the Git checkout path, not the branch name or DECAPOD_* env.
    // Only a Decapod-owned path under `.decapod/workspaces/` or a verified
    // externally provisioned worktree explicitly attached to custody is isolated.
    let is_main_repo = !is_admitted_isolated_workspace(repo_root);

    Ok(GitStatus {
        current_branch,
        is_protected,
        in_worktree,
        worktree_path: if in_worktree {
            Some(repo_root.to_path_buf())
        } else {
            None
        },
        is_main_repo,
        has_local_mods,
    })
}

pub(crate) fn is_in_container_runtime() -> bool {
    Path::new("/.dockerenv").exists()
        || Path::new("/run/.containerenv").exists()
        || std::env::var("CONTAINER_ID").is_ok()
        || std::env::var("DECAPOD_CONTAINER").ok().as_deref() == Some("1")
}

fn check_container_status(_repo_root: &Path) -> Result<ContainerStatus, DecapodError> {
    let in_container = is_in_container_runtime();

    let container_id = if in_container {
        std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|s| s.trim().to_string())
    } else {
        None
    };

    let docker_available = container_runtime::container_runtime_available();

    Ok(ContainerStatus {
        in_container,
        container_id,
        image: std::env::var("DECAPOD_WORKSPACE_IMAGE").ok(),
        docker_available,
    })
}

fn external_task_ref() -> String {
    [
        "DECAPOD_TASK_ID",
        "DECAPOD_EXTERNAL_TASK_ID",
        "BD_TASK_ID",
        "BEADS_TASK_ID",
    ]
    .iter()
    .find_map(|key| {
        std::env::var(key)
            .ok()
            .filter(|value| !value.trim().is_empty())
    })
    .unwrap_or_default()
}

fn create_and_claim_coordination_todo(
    repo_root: &Path,
    agent_id: &str,
) -> Result<AssignedTodoRef, DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let store_root = main_repo.join(".decapod").join("data");
    let external_ref = external_task_ref();
    if !external_ref.is_empty() {
        let tasks = todo::list_tasks(
            &store_root,
            Some("open".to_string()),
            None,
            None,
            None,
            None,
        )?;
        if let Some(task) = tasks.into_iter().find(|task| task.r#ref == external_ref) {
            let claim =
                todo::claim_task(&store_root, &task.id, agent_id, todo::ClaimMode::Exclusive)?;
            if claim.get("status").and_then(|value| value.as_str()) != Some("ok") {
                return Err(DecapodError::ValidationError(format!(
                    "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_TODO_CLAIM_CONFLICT severity=transient auto_remediable=true audience=agent agent_action=\"inspect `decapod todo list`; Decapod already captured external task {external_ref} as a coordination todo, so coordinate with the current claimant or wait for release before launching another workspace\" user_note=\"Decapod is protecting this external task with an exclusive todo claim; no work is lost, but another agent already owns the isolated workspace slot.\"\n{claim}"
                )));
            }
            return Ok(AssignedTodoRef {
                id: task.id,
                hash: task.hash,
            });
        }
    }
    let title = if external_ref.is_empty() {
        format!("Decapod workspace coordination for {agent_id}")
    } else {
        format!("Decapod workspace coordination for {external_ref}")
    };
    let description = if external_ref.is_empty() {
        "Auto-created by decapod workspace ensure so Decapod can enforce exclusive agent ownership while an external todo system may also be in use.".to_string()
    } else {
        format!(
            "Auto-created by decapod workspace ensure to coordinate exclusive Decapod ownership for external task {external_ref}."
        )
    };
    let command = todo::TodoCommand::Add {
        title,
        description,
        priority: "medium".to_string(),
        tags: "workspace,coordination,auto-generated".to_string(),
        owner: String::new(),
        due: None,
        r#ref: external_ref,
        scope: "workspace".to_string(),
        dir: Some(main_repo.to_string_lossy().to_string()),
        depends_on: String::new(),
        blocks: String::new(),
        parent: None,
        one_shot: 1,
    };
    let added = todo::add_task(&store_root, &command)?;
    let id = added
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or_else(|| {
            DecapodError::ValidationError("workspace auto-created todo without id".to_string())
        })?
        .to_string();
    let hash = added
        .get("hash")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let claim = todo::claim_task(&store_root, &id, agent_id, todo::ClaimMode::Exclusive)?;
    if claim.get("status").and_then(|value| value.as_str()) != Some("ok") {
        return Err(DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_TODO_CLAIM_CONFLICT severity=transient auto_remediable=true audience=agent agent_action=\"inspect `decapod todo list`; Decapod created a workspace coordination todo and is waiting for an exclusive claim before container launch continues\" user_note=\"Decapod has captured the workspace intent as a todo; resolve the claim conflict and rerun the command.\"\n{claim}"
        )));
    }
    Ok(AssignedTodoRef { id, hash })
}

fn ensure_assigned_open_tasks(
    repo_root: &Path,
    agent_id: &str,
    current_branch: &str,
) -> Result<Vec<AssignedTodoRef>, DecapodError> {
    let mut assigned_todos = get_assigned_open_tasks(repo_root, agent_id)?;
    claim_branch_scoped_open_tasks(repo_root, agent_id, current_branch, &mut assigned_todos)?;
    if assigned_todos.is_empty() {
        assigned_todos.push(create_and_claim_coordination_todo(repo_root, agent_id)?);
    }
    assigned_todos.sort_by(|a, b| a.id.cmp(&b.id));
    assigned_todos.dedup_by(|a, b| a.id == b.id);
    Ok(assigned_todos)
}

/// Refresh release-bound projections immediately after a workspace is created.
/// This keeps a new worktree aligned with the Decapod binary that will govern it
/// without rewriting agent-authored specification prose.
fn refresh_workspace_release_surfaces(worktree_path: &Path) -> Result<(), DecapodError> {
    entrypoint_integrity::refresh_entrypoint_metadata(worktree_path)?;
    let config = crate::cli::DecapodProjectConfig::load(worktree_path)?;
    project_specs::refresh_specs_from_codebase(worktree_path, &config.repo.capabilities)?;
    container::refresh_managed_dockerfile_release(worktree_path)?;
    Ok(())
}

fn claim_branch_scoped_open_tasks(
    repo_root: &Path,
    agent_id: &str,
    current_branch: &str,
    assigned_todos: &mut Vec<AssignedTodoRef>,
) -> Result<(), DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let store_root = main_repo.join(".decapod").join("data");
    let tasks = todo::list_tasks(
        &store_root,
        Some("open".to_string()),
        None,
        None,
        None,
        None,
    )?;
    let matching_tasks = tasks
        .iter()
        .filter(|task| {
            let candidate = AssignedTodoRef {
                id: task.id.clone(),
                hash: task.hash.clone(),
            };
            branch_contains_any_todo_id_or_hash(current_branch, &[candidate])
        })
        .count();
    if matching_tasks > 1 {
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_AMBIGUOUS_TASK_HASH: branch {current_branch:?} matches {matching_tasks} tasks; use one full task ID in the branch. No task ownership was changed."
        )));
    }
    for task in tasks {
        let todo_ref = AssignedTodoRef {
            id: task.id.clone(),
            hash: task.hash.clone(),
        };
        if !branch_contains_any_todo_id_or_hash(current_branch, std::slice::from_ref(&todo_ref)) {
            continue;
        }
        if task.assigned_to == agent_id {
            assigned_todos.push(todo_ref);
            continue;
        }
        if task
            .owners
            .iter()
            .any(|owner| owner.agent_id == agent_id && owner.claim_type == "secondary")
        {
            return Err(DecapodError::ValidationError(format!(
                "WORKSPACE_SECONDARY_CUSTODY: task {} retains primary custody with {}; create and claim an independent task, then request its own workspace. Secondary membership does not grant the primary lease or checkout.",
                task.id, task.assigned_to
            )));
        }
        if !task.assigned_to.is_empty() && !todo::is_missing_or_unknown_actor(&task.assigned_to) {
            return Err(DecapodError::ValidationError(format!(
                "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_BRANCH_TODO_CLAIM_CONFLICT severity=transient auto_remediable=true audience=agent agent_action=\"switch to the agent that owns todo {} or choose a different todo-scoped workspace; Decapod is preventing cross-work while preserving the captured todo\" user_note=\"This branch already belongs to another agent's Decapod todo claim; use the owner or a different todo-scoped workspace.\"\nBranch '{}' is scoped to todo {} but it is already claimed by {}.",
                task.id, current_branch, task.id, task.assigned_to
            )));
        }
        let claim = todo::claim_task(&store_root, &task.id, agent_id, todo::ClaimMode::Exclusive)?;
        if claim.get("status").and_then(|value| value.as_str()) != Some("ok") {
            return Err(DecapodError::ValidationError(format!(
                "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_BRANCH_TODO_CLAIM_CONFLICT severity=transient auto_remediable=true audience=agent agent_action=\"inspect `decapod todo list`; Decapod found the branch-scoped todo {} and needs its exclusive claim before container launch continues\" user_note=\"The branch todo is captured; resolve the claim conflict and rerun the workspace command.\"\n{}",
                task.id, claim
            )));
        }
        assigned_todos.push(todo_ref);
    }
    Ok(())
}

/// Prepare branch-local governance before a mutating agent entrypoint exposes
/// inherited plan/trajectory context. Read-only status never calls this helper.
pub fn initialize_workbranch_governance(
    repo_root: &Path,
    agent_id: &str,
    explicit_base: Option<&str>,
) -> Result<(), DecapodError> {
    initialize_workbranch_governance_at(repo_root, agent_id, explicit_base, None)
}

pub(crate) fn initialize_workbranch_governance_at(
    repo_root: &Path,
    agent_id: &str,
    explicit_base: Option<&str>,
    created_base: Option<&str>,
) -> Result<(), DecapodError> {
    initialize_workbranch_governance_with_task(
        repo_root,
        agent_id,
        None,
        explicit_base,
        created_base,
    )
}

pub(crate) fn initialize_workbranch_governance_with_task(
    repo_root: &Path,
    agent_id: &str,
    explicit_task_id: Option<&str>,
    explicit_base: Option<&str>,
    created_base: Option<&str>,
) -> Result<(), DecapodError> {
    let status = get_workspace_status_for_actor(repo_root, agent_id)?;
    if !status.git.in_worktree || !status.can_work {
        return Ok(());
    }
    let base_branch = resolve_base_branch(repo_root, explicit_base);
    let base_ref = base_ref_for_branch(repo_root, &base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!("WORKSPACE_BASE_UNRESOLVED: {base_branch}"))
    })?;
    let main = get_main_repo_root(repo_root)?;
    let store_root = main.join(".decapod/data");
    // In Cloud or State mode, never read or create `.decapod/data/decapod.db` when seeding
    // workbranch governance; source task metadata comes from Cloud custody or `<repo>.decapod`.
    let is_cloud = crate::core::cloud_workspace::is_cloud_project(repo_root)
        || crate::core::cloud_workspace::is_cloud_project(&main);
    let is_state = crate::core::state_runtime::is_state_project(repo_root)
        || crate::core::state_runtime::is_state_project(&main);
    let bound_task_id = explicit_task_id
        .map(str::to_owned)
        .or_else(|| verified_external_authoring_binding(repo_root).map(|b| b.task_id));
    let mut explicit_selected: Option<todo::Task> = None;
    if let Some(ref task_id) = bound_task_id
        && !is_cloud
        && (is_state || store_root.join("decapod.db").exists())
    {
        explicit_selected = todo::get_task(&store_root, task_id)?;
    }
    let tasks = if explicit_selected.is_some() {
        Vec::new()
    } else if is_cloud {
        crate::core::cloud_workspace::hosted_tasks_for_governance_seed(&main, repo_root, agent_id)?
    } else if is_state || store_root.join("decapod.db").exists() {
        todo::list_tasks(&store_root, Some("open".into()), None, None, None, None)?
    } else {
        Vec::new()
    };
    let selected: Vec<&todo::Task> = if let Some(ref task) = explicit_selected {
        vec![task]
    } else {
        let scoped: Vec<_> = tasks
            .iter()
            .filter(|task| {
                branch_contains_any_todo_id_or_hash(
                    &status.git.current_branch,
                    &[AssignedTodoRef {
                        id: task.id.clone(),
                        hash: task.hash.clone(),
                    }],
                )
            })
            .collect();
        if scoped.len() > 1 {
            return Err(DecapodError::ValidationError("WORKSPACE_AMBIGUOUS_TASK_HASH: branch matches multiple tasks; existing governance was preserved".into()));
        }
        if let Some(task) = scoped.first()
            && task.assigned_to != agent_id
        {
            return Err(DecapodError::ValidationError(format!(
                "WORKSPACE_BRANCH_TODO_CLAIM_CONFLICT: branch task {} must be claimed by {agent_id} before initialization; existing governance was preserved",
                task.id
            )));
        }
        let owned: Vec<_> = tasks
            .iter()
            .filter(|task| task.assigned_to == agent_id)
            .collect();
        if scoped.is_empty()
            && owned.len() == 1
            && extract_task_ids_from_branch(&status.git.current_branch).is_empty()
        {
            owned
        } else {
            scoped
        }
    };
    let context = if selected.len() == 1 {
        let task = selected[0];
        let scope = crate::core::fleet_coord::parse_scope_entries(&task.scope)
            .map_err(DecapodError::ValidationError)?;
        Some(crate::core::governance_document::BranchWorkContext {
            title: task.title.clone(),
            intent: if task.description.trim().is_empty() {
                task.title.clone()
            } else {
                format!("{}\n\n{}", task.title, task.description)
            },
            todo_ids: vec![task.id.clone()],
            scope,
        })
    } else {
        None
    };
    crate::core::governance_document::initialize_workbranch_at(
        repo_root,
        &base_ref,
        context.as_ref(),
        created_base,
    )?;
    if selected.len() == 1 {
        crate::core::trajectory::reconcile_task_scope_projection(
            repo_root,
            &selected[0].id,
            &selected[0].scope,
        )?;
    }
    Ok(())
}

/// Explicitly adopt an externally provisioned Git worktree into Decapod
/// authoring custody for the caller's already-claimed task (#2215).
pub fn attach_external_workspace(
    repo_root: &Path,
    task_id: &str,
    external_ref: Option<&str>,
    agent_id: &str,
) -> Result<ExternalWorkspaceAttachReport, DecapodError> {
    if todo::is_missing_or_unknown_actor(agent_id) {
        return Err(todo::authoring_actor_required_error());
    }
    if has_symlink_alias(repo_root) {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: symlink-aliased checkout path is refused".into(),
        ));
    }
    let Some(checkout) = git_toplevel(repo_root)? else {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: current directory is not a Git repository".into(),
        ));
    };
    if has_symlink_alias(&checkout) {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: symlink-aliased checkout path is refused".into(),
        ));
    }
    if crate::core::cloud_workspace::is_cloud_project(&checkout) {
        return Err(DecapodError::ValidationError(
            "AUTHORING_PROFILE_UNSUPPORTED: cloud task profiles do not bind host-local external checkouts via local SQLite custody".into(),
        ));
    }
    let main_repo = get_main_repo_root(&checkout)?;
    let store_root = main_repo.join(".decapod").join("data");
    let is_state = crate::core::state_runtime::is_state_project(&checkout)
        || crate::core::state_runtime::is_state_project(&main_repo);
    db::storage_health_preflight(&store_root).map_err(|e| {
        DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_STORAGE_PREFLIGHT_FAILED severity=transient auto_remediable=true audience=agent agent_action=\"verify .decapod/data directory is accessible and has correct permissions\" user_note=\"Workspace storage preflight failed.\"\n{e}"
        ))
    })?;
    if !is_state {
        todo::initialize_todo_db(&store_root).map_err(|e| {
            DecapodError::ValidationError(format!(
                "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_SCHEMA_REPAIR_FAILED severity=transient auto_remediable=true audience=agent agent_action=\"rerun workspace attach after confirming .decapod/data is writable\" user_note=\"Decapod could not reconcile the canonical workspace datastore schema.\"\n{e}"
            ))
        })?;
    }

    let binding =
        todo::admit_external_authoring(&store_root, &checkout, agent_id, task_id, external_ref)?;
    initialize_workbranch_governance_with_task(
        &checkout,
        agent_id,
        Some(&binding.task_id),
        None,
        None,
    )?;
    refresh_workspace_release_surfaces(&checkout)?;
    let workspace = get_workspace_status_for_actor(&checkout, agent_id)?;
    Ok(ExternalWorkspaceAttachReport { binding, workspace })
}

/// Release the Decapod custody binding for an externally provisioned Git
/// worktree without touching, migrating, or deleting the worktree directory,
/// branch, or uncommitted files (#2215).
pub fn detach_external_workspace(
    repo_root: &Path,
    agent_id: &str,
) -> Result<ExternalWorkspaceDetachReport, DecapodError> {
    if todo::is_missing_or_unknown_actor(agent_id) {
        return Err(todo::authoring_actor_required_error());
    }
    if has_symlink_alias(repo_root) {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: symlink-aliased checkout path is refused".into(),
        ));
    }
    let Some(checkout) = git_toplevel(repo_root)? else {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: current directory is not a Git repository".into(),
        ));
    };
    if has_symlink_alias(&checkout) {
        return Err(DecapodError::ValidationError(
            "AUTHORING_CHECKOUT_UNVERIFIED: symlink-aliased checkout path is refused".into(),
        ));
    }
    let main_repo = get_main_repo_root(&checkout)?;
    let store_root = main_repo.join(".decapod").join("data");
    let branch = get_current_branch(&checkout).unwrap_or_default();
    let detached = todo::detach_external_authoring(&store_root, &checkout, agent_id)?;
    Ok(ExternalWorkspaceDetachReport {
        detached: detached.is_some(),
        worktree_path: checkout,
        branch,
        task_id: detached.as_ref().map(|b| b.task_id.clone()),
        ownership_kind: detached.as_ref().map(|b| b.ownership_kind.clone()),
        worktree_preserved: true,
    })
}

/// Ensure/create isolated workspace
pub fn ensure_workspace(
    repo_root: &Path,
    config: Option<WorkspaceConfig>,
    agent_id: &str,
) -> Result<WorkspaceStatus, DecapodError> {
    if todo::is_missing_or_unknown_actor(agent_id) {
        return Err(todo::authoring_actor_required_error());
    }
    let requested_base_is_cloud = config
        .as_ref()
        .and_then(|c| c.base_branch.as_deref())
        .zip(get_main_repo_root(repo_root).ok())
        .is_some_and(|(base, main)| {
            crate::core::cloud_workspace::committed_ref_is_cloud_project(&main, base)
        });
    if crate::core::cloud_workspace::is_cloud_project(repo_root) || requested_base_is_cloud {
        return ensure_cloud_workspace(repo_root, config, agent_id);
    }
    let main_repo = get_main_repo_root(repo_root)?;
    verify_workspace_parent(&main_repo)?;
    let source_inventory = root_isolation(&main_repo)?;
    let store_root = main_repo.join(".decapod").join("data");
    let is_state = crate::core::state_runtime::is_state_project(repo_root)
        || crate::core::state_runtime::is_state_project(&main_repo);
    db::storage_health_preflight(&store_root).map_err(|e| {
        DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_STORAGE_PREFLIGHT_FAILED severity=transient auto_remediable=true audience=agent agent_action=\"verify .decapod/data directory is accessible and has correct permissions; if storage is full, free up space or use a different store root\" user_note=\"Workspace storage preflight failed; the agent should verify storage health or report the concrete blocker.\"\n{e}"
        ))
    })?;
    // Workspace creation is also an entry point for RPC callers, which may
    // bypass the normal command migration funnel. Reconcile the canonical
    // todo/policy schema before any branch/task lookup so a partial datastore
    // cannot surface an internal `no such table` error (#1295).
    if !is_state {
        todo::initialize_todo_db(&store_root).map_err(|e| {
            DecapodError::ValidationError(format!(
                "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_SCHEMA_REPAIR_FAILED severity=transient auto_remediable=true audience=agent agent_action=\"rerun workspace ensure after confirming .decapod/data is writable\" user_note=\"Decapod could not reconcile the canonical workspace datastore schema.\"\n{e}"
            ))
        })?;
    }

    // Best-effort bounded daemonless GC pass on workspace ensure (#2034).
    let _ = crate::core::workspace_gc::reconcile_bounded(&main_repo, "workspace.ensure", false);

    let mut status = get_workspace_status_for_actor(repo_root, agent_id)?;
    if status.git.in_worktree
        && config
            .as_ref()
            .and_then(|c| c.branch.as_deref())
            .is_some_and(|branch| branch != status.git.current_branch)
    {
        return Err(DecapodError::ValidationError("WORKSPACE_DESTINATION_MISMATCH: this checkout is already on another branch; provision the independent task's separate workspace from the repository root".into()));
    }
    let upgrade_container = config.as_ref().map(|c| c.use_container).unwrap_or(false);
    let task_branch = if status.git.in_worktree {
        status.git.current_branch.as_str()
    } else {
        config
            .as_ref()
            .and_then(|c| c.branch.as_deref())
            .unwrap_or("")
    };
    let assigned_todos = ensure_assigned_open_tasks(repo_root, agent_id, task_branch)?;

    // If we're already in a valid worktree, on todo-scoped branch, and no upgrade needed, we're good.
    // Relaxation for Issue #586: Allow non-scoped branches in worktrees if using external tracker
    // or if the project has explicitly opted into external tracker compatibility in config.toml.
    let allow_unscoped = !external_task_ref().is_empty() || is_external_tracker_config(repo_root);

    if status.git.in_worktree
        && !assigned_todos.is_empty()
        && !branch_contains_any_todo_id_or_hash(&status.git.current_branch, &assigned_todos)
        && !allow_unscoped
    {
        return Err(DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=WORKSPACE_BRANCH_NOT_TODO_SCOPED severity=transient auto_remediable=true audience=agent agent_action=\"switch to a branch that includes one of the assigned todo IDs or hashes: {}\" user_note=\"Current branch is not todo-scoped; the agent should switch to a properly scoped branch or create one.\"\nCurrent worktree branch '{}' is not todo-scoped. Branch must include one of assigned todo IDs or hashes: {}.",
            render_todo_refs(&assigned_todos),
            status.git.current_branch,
            render_todo_refs(&assigned_todos)
        )));
    }

    if status.can_work
        && status.git.in_worktree
        && !status.git.is_protected
        && (!upgrade_container || status.container.in_container)
    {
        todo::admit_authoring(&store_root, repo_root, agent_id)?;
        if let Ok(Some(task_id)) =
            crate::core::effective_grant::find_active_task_for_checkout(repo_root, &store_root)
        {
            crate::core::effective_grant::enforce_task_operation_if_delegated(
                repo_root,
                &store_root,
                "workspace.ensure",
                agent_id,
                &task_id,
                None,
                &[],
            )?;
        }
        initialize_workbranch_governance(
            repo_root,
            agent_id,
            config.as_ref().and_then(|c| c.base_branch.as_deref()),
        )?;
        return Ok(status);
    }

    // An explicitly task-scoped branch must not change its destination when
    // another independent task is claimed by this coordinating agent.
    let scoped_todos: Vec<_> = assigned_todos
        .iter()
        .filter(|todo| {
            config
                .as_ref()
                .and_then(|cfg| cfg.branch.as_deref())
                .is_none_or(|branch| {
                    branch_contains_any_todo_id_or_hash(branch, std::slice::from_ref(*todo))
                })
        })
        .cloned()
        .collect();
    if config
        .as_ref()
        .and_then(|cfg| cfg.branch.as_deref())
        .is_some()
        && scoped_todos.len() > 1
    {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_AMBIGUOUS_TASK_HASH: requested branch matches multiple tasks; select one full task ID without changing existing claims.".to_string()
        ));
    }
    let todo_scope = build_todo_scope_component(&scoped_todos);
    let generated_branch_scope = build_generated_branch_scope(&scoped_todos);
    let config = if let Some(cfg) = config {
        if let Some(branch) = cfg.branch.as_ref()
            && !branch_contains_any_todo_id_or_hash(branch, &assigned_todos)
        {
            return Err(DecapodError::ValidationError(format!(
                "Requested branch '{}' must include an assigned todo ID/hash (one of: {}).",
                branch,
                render_todo_refs(&assigned_todos)
            )));
        }
        let branch = cfg.branch.unwrap_or_else(|| {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            format!(
                "agent/{}/{}-{}",
                sanitize_agent_id(agent_id),
                generated_branch_scope,
                ts
            )
        });
        WorkspaceConfig {
            branch: Some(branch),
            use_container: cfg.use_container,
            base_image: cfg.base_image,
            base_branch: cfg.base_branch,
        }
    } else {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        WorkspaceConfig {
            branch: Some(format!(
                "agent/{}/{}-{}",
                sanitize_agent_id(agent_id),
                generated_branch_scope,
                ts
            )),
            use_container: false,
            base_image: None,
            base_branch: None,
        }
    };
    let branch = config.branch.as_deref().ok_or_else(|| {
        DecapodError::ValidationError("workspace branch resolution failed".to_string())
    })?;

    // 1. Ensure git worktree
    let (worktree_path, created_base) = if status.git.in_worktree {
        (repo_root.to_path_buf(), None)
    } else {
        let base_branch = config
            .base_branch
            .as_deref()
            .map(str::to_string)
            .unwrap_or_else(|| resolve_base_branch(&main_repo, None));
        let task = scoped_todos
            .iter()
            .find(|todo| branch_contains_any_todo_id_or_hash(branch, std::slice::from_ref(*todo)));
        create_worktree_for_task(
            repo_root,
            branch,
            agent_id,
            &todo_scope,
            &base_branch,
            task.map(|task| task.id.as_str()),
        )?
    };

    if status.git.in_worktree
        && allow_unscoped
        && is_canonical_decapod_workspace_path(&worktree_path)
        && assigned_todos.len() == 1
        && !branch_contains_any_todo_id_or_hash(&status.git.current_branch, &assigned_todos)
    {
        let ext_ref = external_task_ref();
        let ext_ref = (!ext_ref.is_empty()).then_some(ext_ref);
        todo::authoring::admit_external_authoring_for_operation(
            &store_root,
            &worktree_path,
            agent_id,
            &assigned_todos[0].id,
            ext_ref.as_deref(),
            "workspace.ensure",
        )?;
    } else {
        todo::admit_authoring(&store_root, &worktree_path, agent_id)?;
        if let Ok(Some(task_id)) =
            crate::core::effective_grant::find_active_task_for_checkout(&worktree_path, &store_root)
        {
            crate::core::effective_grant::enforce_task_operation_if_delegated(
                &worktree_path,
                &store_root,
                "workspace.ensure",
                agent_id,
                &task_id,
                None,
                &[],
            )?;
        }
    }
    initialize_workbranch_governance_at(
        &worktree_path,
        agent_id,
        config.base_branch.as_deref(),
        created_base.as_deref(),
    )?;
    refresh_workspace_release_surfaces(&worktree_path)?;

    // 2. Ensure container (if requested)
    if config.use_container && !status.container.in_container {
        if let Some(blocker) = container_snapshot_policy_blocker(&worktree_path) {
            status = get_workspace_status_for_actor(&worktree_path, agent_id)?;
            status.can_work = false;
            status.required_actions.push(blocker.resolve_hint.clone());
            status.blockers.push(blocker);
            status.root_isolation = Some(source_inventory);
            return Ok(status);
        }
        let mut ownership =
            crate::core::workspace_lifecycle::acquire_registered(&main_repo, &worktree_path)?;
        let runtime = container_runtime::find_container_runtime()?;
        ownership.require_container(&runtime)?;
        crate::plugins::container::prepare_generated_container_profile(&worktree_path)?;
        let image_tag = workspace_image_tag(agent_id, branch);
        build_workspace_image(&worktree_path, &image_tag, &runtime)?;
        let _ = crate::core::workspace_ledger::register_container_artifact(
            &main_repo,
            &worktree_path,
            crate::core::workspace_ledger::ManagedResourceKind::ContainerImage,
            ownership.invocation(),
            &runtime,
            &image_tag,
            Some(branch.to_string()),
            extract_task_ids_from_branch(branch).into_iter().next(),
        );

        // Return blocker telling agent to enter container
        // We re-read status but override the blocker/container info
        status = get_workspace_status_for_actor(&worktree_path, agent_id)?;
        let container_command = container_workspace_launch_command(
            &main_repo,
            &worktree_path,
            &runtime,
            &image_tag,
            ownership.invocation(),
        )?;
        status.blockers.push(Blocker {
            kind: BlockerKind::WorkspaceRequired,
            message: "Container environment prepared; its launch command will seed a private local data-store snapshot.".to_string(),
            resolve_hint: container_command,
        });
        status
            .required_actions
            .push("Enter containerized workspace".to_string());
        status.root_isolation = Some(source_inventory);
        return Ok(status);
    }

    // Return the exact pre-setup ownership inventory, including ignored paths.
    let mut result = get_workspace_status_for_actor(&worktree_path, agent_id)?;
    result.root_isolation = Some(source_inventory);
    Ok(result)
}

fn ensure_cloud_workspace(
    repo_root: &Path,
    config: Option<WorkspaceConfig>,
    agent_id: &str,
) -> Result<WorkspaceStatus, DecapodError> {
    let config = config.unwrap_or(WorkspaceConfig {
        branch: None,
        use_container: false,
        base_image: None,
        base_branch: None,
    });
    let main_repo = get_main_repo_root(repo_root)?;
    let _ =
        crate::core::workspace_gc::reconcile_bounded(&main_repo, "workspace.ensure.cloud", false);
    let identity = crate::core::repo_identity::resolve_repository_identity(&main_repo)?;
    let source_inventory = root_isolation(repo_root)?;
    let status = get_workspace_status_for_actor(repo_root, agent_id)?;
    if status.git.in_worktree
        && config
            .branch
            .as_deref()
            .is_some_and(|branch| branch != status.git.current_branch)
    {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_DESTINATION_MISMATCH: this checkout is already on another branch; provision the independent task's separate workspace from the repository root".into(),
        ));
    }

    if status.git.in_worktree
        && !status.git.is_protected
        && is_canonical_decapod_workspace_path(repo_root)
        && (!config.use_container || status.container.in_container)
        && crate::core::cloud_workspace::is_container_relay_active()
    {
        crate::core::cloud_workspace::check_cloud_authoring(&main_repo, repo_root, agent_id, true)?;
        initialize_workbranch_governance_at(
            repo_root,
            agent_id,
            config.base_branch.as_deref(),
            None,
        )?;
        refresh_workspace_release_surfaces(repo_root)?;
        let mut ensured = get_workspace_status_for_actor(repo_root, agent_id)?;
        ensured.root_isolation = Some(source_inventory);
        return Ok(ensured);
    }

    let base_branch = resolve_base_branch(&main_repo, config.base_branch.as_deref());
    let config_root =
        crate::core::cloud_workspace::resolve_cloud_config_root(&main_repo, repo_root);
    let hosted_tasks = if crate::core::cloud_workspace::is_cloud_project(config_root) {
        crate::core::cloud_workspace::list_hosted_open_tasks_blocking(config_root, &identity)?
    } else {
        crate::core::cloud_workspace::list_hosted_open_tasks_for_cloud_ref_blocking(
            &main_repo,
            &base_branch,
            &identity,
        )?
    };
    let claimed_for_actor: Vec<_> = hosted_tasks
        .iter()
        .filter(|t| t.status == "in_progress" && t.assignee.as_deref() == Some(agent_id))
        .collect();

    let requested_branch = if let Some(explicit) = config.branch.clone() {
        explicit
    } else if status.git.in_worktree && status.can_work {
        status.git.current_branch.clone()
    } else {
        let primary = claimed_for_actor.first().ok_or_else(|| {
            DecapodError::ValidationError(format!(
                "TODO_CUSTODY_REQUIRED: no actively claimed hosted task for '{agent_id}'; run `decapod todo claim --id <task-id>` first"
            ))
        })?;
        format!("agent/{}/{}-work", sanitize_agent_id(agent_id), primary.id)
    };

    if is_branch_protected(&requested_branch) {
        return Err(DecapodError::ValidationError(format!(
            "PROTECTED_BRANCH_REFUSED: cannot provision workspace on protected branch '{requested_branch}'"
        )));
    }

    let branch_task_ids = extract_task_ids_from_branch(&requested_branch);
    if branch_task_ids.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "BRANCH_TASK_ID_REQUIRED: workspace branch '{requested_branch}' must reference the claimed hosted task ID"
        )));
    }

    let (worktree_path, created_base) =
        if status.git.in_worktree && is_canonical_decapod_workspace_path(repo_root) {
            if let Some(ref wt_path) = status.git.worktree_path {
                (wt_path.clone(), None)
            } else {
                (repo_root.to_path_buf(), None)
            }
        } else {
            create_worktree(
                &main_repo,
                &requested_branch,
                agent_id,
                "cloud",
                &base_branch,
            )?
        };

    let mut ownership =
        crate::core::workspace_lifecycle::acquire_registered(&main_repo, &worktree_path)?;
    let (mut custody_record, _tasks) = crate::core::cloud_workspace::admit_cloud_checkout(
        &main_repo,
        &worktree_path,
        &requested_branch,
        agent_id,
        Some(ownership.invocation()),
        config.use_container,
    )?;

    initialize_workbranch_governance_at(
        &worktree_path,
        agent_id,
        config.base_branch.as_deref(),
        created_base.as_deref(),
    )?;
    refresh_workspace_release_surfaces(&worktree_path)?;

    if config.use_container && !status.container.in_container {
        let runtime = container_runtime::find_container_runtime()?;
        ownership.require_container(&runtime)?;
        custody_record.container_expected = true;
        custody_record.container_runtime = Some(runtime.clone());
        custody_record.invocation_id = Some(ownership.invocation().to_string());
        let custody_store = crate::core::cloud_workspace::CloudCustodyStore::machine()?;
        custody_store.save(&main_repo, &custody_record)?;

        crate::plugins::container::prepare_generated_container_profile(&worktree_path)?;
        let image_tag = workspace_image_tag(agent_id, &requested_branch);
        build_workspace_image(&worktree_path, &image_tag, &runtime)?;
        let _ = crate::core::workspace_ledger::register_container_artifact(
            &main_repo,
            &worktree_path,
            crate::core::workspace_ledger::ManagedResourceKind::ContainerImage,
            ownership.invocation(),
            &runtime,
            &image_tag,
            Some(requested_branch.clone()),
            extract_task_ids_from_branch(&requested_branch)
                .into_iter()
                .next(),
        );

        let mut container_status = get_workspace_status_for_actor(&worktree_path, agent_id)?;
        let container_command =
            crate::core::cloud_workspace::cloud_container_workspace_launch_command(
                &main_repo,
                &worktree_path,
                &runtime,
                &image_tag,
                ownership.invocation(),
                &custody_record,
                None,
            )?;
        container_status.blockers.push(Blocker {
            kind: BlockerKind::WorkspaceRequired,
            message: "Cloud container environment prepared with non-secret custody handoff (no local SQLite store).".to_string(),
            resolve_hint: container_command,
        });
        container_status
            .required_actions
            .push("Enter containerized Cloud workspace".to_string());
        container_status.root_isolation = Some(source_inventory);
        return Ok(container_status);
    }

    let mut ensured = get_workspace_status_for_actor(&worktree_path, agent_id)?;
    ensured.root_isolation = Some(source_inventory);
    Ok(ensured)
}

fn create_worktree(
    repo_root: &Path,
    branch: &str,
    agent_id: &str,
    todo_scope: &str,
    base_branch: &str,
) -> Result<(PathBuf, Option<String>), DecapodError> {
    create_worktree_for_task(repo_root, branch, agent_id, todo_scope, base_branch, None)
}

fn create_worktree_for_task(
    repo_root: &Path,
    branch: &str,
    agent_id: &str,
    todo_scope: &str,
    base_branch: &str,
    workstream_id: Option<&str>,
) -> Result<(PathBuf, Option<String>), DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let workspaces_dir = main_repo.join(".decapod").join("workspaces");
    verify_workspace_parent(&main_repo)?;
    crate::core::fs_permissions::ensure_private_dir(&workspaces_dir)
        .map_err(DecapodError::IoError)?;

    let worktree_name = format!(
        "{}-{}-{}",
        sanitize_agent_id(agent_id),
        todo_scope,
        branch.replace('/', "-")
    );
    let worktree_path = workspaces_dir.join(&worktree_name);

    if prepare_worktree_target(&main_repo, &worktree_path, branch)? {
        return Ok((worktree_path, None));
    }

    // Prefer the fetched remote tip so claim/ensure does not snapshot a
    // stale local protected branch (GitHub #1259).
    fetch_base_branch_best_effort(&main_repo, base_branch);
    let start_point = base_ref_for_branch(&main_repo, base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_BASE_UNRESOLVED: committed base {base_branch:?} does not exist; fetch or select an existing committed base. Source files were preserved."
        ))
    })?;

    let resolved_base = Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            &format!("{start_point}^{{commit}}"),
        ])
        .current_dir(&main_repo)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !resolved_base.status.success() {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_BASE_UNRESOLVED: selected base disappeared".into(),
        ));
    }
    let base_commit = String::from_utf8_lossy(&resolved_base.stdout)
        .trim()
        .to_string();
    let _admission_lease = crate::core::workspace_lifecycle::acquire_admission_lease(&main_repo)?;
    // A separate creator may have registered this checkout while the base was fetched.
    if prepare_worktree_target(&main_repo, &worktree_path, branch)? {
        return Ok((worktree_path, None));
    }
    let admission = crate::core::workspace_capacity::admit_new_workspace(
        &main_repo,
        &workspaces_dir,
        &base_commit,
        false,
        workstream_id,
    )?;
    let is_cloud_base = crate::core::cloud_workspace::is_cloud_project(&main_repo)
        || crate::core::cloud_workspace::committed_ref_is_cloud_project(&main_repo, &base_commit);
    let mut ownership = crate::core::workspace_lifecycle::reserve_with_backend(
        &main_repo,
        &worktree_path,
        false,
        is_cloud_base,
    )?;

    // git worktree add [--no-checkout] <path> -b <branch> <base-ref>
    let use_sparse =
        admission.isolation_mode == crate::core::workspace_ledger::IsolationMode::SparseWorktree;
    let mut args = vec![
        "-C".to_string(),
        main_repo.to_string_lossy().to_string(),
        "worktree".to_string(),
        "add".to_string(),
    ];
    if use_sparse {
        args.push("--no-checkout".to_string());
    }
    args.push("-b".to_string());
    args.push(branch.to_string());
    args.push(worktree_path.to_string_lossy().to_string());
    args.push(base_commit.clone());
    let output = Command::new("git")
        .args(&args)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_CREATE_FAILED: isolated workspace was not created; existing branches and source files were preserved. Choose an unused task branch or inspect the named registered workspace. {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    if use_sparse {
        crate::core::workspace_capacity::configure_sparse_worktree(&worktree_path, &[])?;
        let checkout = Command::new("git")
            .args([
                "-C",
                worktree_path.to_str().unwrap_or("."),
                "checkout",
                branch,
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if !checkout.status.success() {
            return Err(DecapodError::ValidationError(format!(
                "WORKSPACE_CREATE_FAILED: sparse worktree checkout failed: {}",
                String::from_utf8_lossy(&checkout.stderr).trim()
            )));
        }
    }

    ownership.mark_ready()?;
    let task_id = workstream_id
        .map(str::to_owned)
        .or_else(|| extract_task_ids_from_branch(branch).into_iter().next());
    let registered = crate::core::workspace_ledger::register_worktree_resource_with_workstream(
        &main_repo,
        &worktree_path,
        ownership.invocation(),
        ownership.directory_identity(),
        admission.isolation_mode,
        branch,
        &base_commit,
        task_id,
        Some(agent_id.to_string()),
        workstream_id.map(str::to_owned),
    );
    if workstream_id.is_some()
        && admission
            .policy
            .workstream_budget_bytes
            .is_some_and(|n| n > 0)
    {
        registered?;
    }
    Ok((worktree_path, Some(base_commit)))
}

fn prepare_worktree_target(
    main_repo: &Path,
    worktree_path: &Path,
    branch: &str,
) -> Result<bool, DecapodError> {
    let metadata = match std::fs::symlink_metadata(worktree_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if metadata.is_dir()
        && registered_worktree_paths(main_repo)?
            .contains(&normalize_path_for_compare(worktree_path))
        && get_current_branch(worktree_path)? == branch
    {
        return Ok(true);
    }
    match crate::core::workspace_lifecycle::acquire(main_repo, worktree_path)? {
        Some(owned)
            if !owned.is_ready()
                && !owned.container_expected()
                && std::fs::read_dir(worktree_path)?.next().is_none() =>
        {
            owned.remove_empty()?;
            Ok(false)
        }
        _ => Err(workspace_path_collision(
            worktree_path,
            "existing_unowned_workspace_target",
        )),
    }
}

#[allow(dead_code)]
fn require_worktree_disk_headroom(
    repo: &Path,
    workspace_parent: &Path,
    base_commit: &str,
) -> Result<(), DecapodError> {
    crate::core::workspace_capacity::require_worktree_disk_headroom(
        repo,
        workspace_parent,
        base_commit,
    )
}

fn workspace_path_collision(path: &Path, kind: &str) -> DecapodError {
    let file_type = std::fs::symlink_metadata(path)
        .map(|metadata| {
            if metadata.file_type().is_symlink() {
                "symlink"
            } else if metadata.is_dir() {
                "directory"
            } else if metadata.is_file() {
                "file"
            } else {
                "special"
            }
        })
        .unwrap_or("unavailable");
    let detail = serde_json::json!({
        "code": "WORKSPACE_PATH_OWNERSHIP_CONFLICT",
        "path": path,
        "ownership": "unverified",
        "type": kind,
        "file_type": file_type,
        "action": "preserve this path; choose another workspace or ask its owner to resolve the collision",
    });
    DecapodError::ValidationError(detail.to_string())
}

fn verify_workspace_parent(main_repo: &Path) -> Result<(), DecapodError> {
    for path in [
        main_repo.join(".decapod"),
        main_repo.join(".decapod/workspaces"),
    ] {
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(workspace_path_collision(
                    &path,
                    "non_directory_or_symlink_parent",
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(DecapodError::IoError(err)),
        }
    }
    Ok(())
}

/// Environment override for bounded checkout observation Git timeouts (#2908).
pub const OBSERVE_CHECKOUT_TIMEOUT_ENV: &str = "DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS";

/// Diagnostic marker distinguishing VirtioFS/load timeout from checkout mutation (#2908).
pub const OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER: &str = "TIMEOUT_UNDER_LOAD";

/// Minimum bounded timeout (seconds) for checkout observation probes (`INV-BOUNDED-VALIDATE`).
pub const MIN_OBSERVE_CHECKOUT_TIMEOUT_SECS: u64 = 15;

/// Default bounded timeout (seconds) for native host checkout observation probes.
pub const DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS: u64 = 15;

/// Default bounded timeout (seconds) for containerized/VirtioFS or loaded host probes (#2908).
pub const CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS: u64 = 45;

/// Maximum bounded ceiling (seconds) for checkout observation probes (`INV-BOUNDED-VALIDATE`).
pub const MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS: u64 = 180;

const MAX_CHECKOUT_OBSERVE_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

fn observe_checkout_container_or_load() -> bool {
    let in_container = env_bool("DECAPOD_CONTAINER", false)
        || Path::new("/.dockerenv").exists()
        || Path::new("/run/.containerenv").exists()
        || env::var("container")
            .ok()
            .is_some_and(|value| !value.trim().is_empty());
    in_container || crate::core::validation_runtime::local_preflight::host_under_ambient_load()
}

/// Parse and clamp the bounded checkout observation Git timeout (`INV-BOUNDED-VALIDATE`, #2908).
/// Zero, invalid, or oversized values never disable or exceed `MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS`.
pub fn resolve_observe_checkout_timeout_from_raw(
    raw: Option<&str>,
    container_or_load: bool,
) -> std::time::Duration {
    let default_secs = if container_or_load {
        CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS
    } else {
        DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS
    };
    let secs = raw
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&value| value > 0)
        .map(|value| {
            value.clamp(
                MIN_OBSERVE_CHECKOUT_TIMEOUT_SECS,
                MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS,
            )
        })
        .unwrap_or(default_secs);
    std::time::Duration::from_secs(secs)
}

/// Resolve the active bounded timeout for `observe_checkout()` and `git worktree list` (#2908).
pub fn resolve_observe_checkout_timeout() -> std::time::Duration {
    let raw = env::var(OBSERVE_CHECKOUT_TIMEOUT_ENV).ok();
    resolve_observe_checkout_timeout_from_raw(raw.as_deref(), observe_checkout_container_or_load())
}

/// Typed timeout-under-load error from bounded checkout observation (`observe_checkout_checked`).
/// Strictly fail-closed: timeouts never pass as verified checkouts (#2908).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutObservationTimeout {
    pub subcommand: String,
    pub timeout: std::time::Duration,
    pub is_worktree_list: bool,
}

impl CheckoutObservationTimeout {
    pub fn to_decapod_error(&self, base_code: &str) -> DecapodError {
        if self.is_worktree_list {
            DecapodError::ValidationError(format!(
                "{base_code}: {OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER}: bounded `git {}` timed out after {}s under VirtioFS or ambient host load (not confirmed checkout drift or unregistered worktree). Checkout verification remains fail-closed; reclaim stale merged worktrees with `decapod workspace prune-merged` or raise `{OBSERVE_CHECKOUT_TIMEOUT_ENV}` (up to {MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS}s) and retry.",
                self.subcommand,
                self.timeout.as_secs()
            ))
        } else {
            DecapodError::ValidationError(format!(
                "{base_code}: {OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER}: bounded `git {}` timed out after {}s during checkout verification under VirtioFS or ambient host load (not confirmed checkout drift). Checkout verification remains fail-closed; retry with `--wait-for-slot` or raise `{OBSERVE_CHECKOUT_TIMEOUT_ENV}` (up to {MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS}s).",
                self.subcommand,
                self.timeout.as_secs()
            ))
        }
    }
}

fn listed_worktrees_with_git(
    git_program: &Path,
    main_repo: &Path,
    timeout: std::time::Duration,
) -> Result<String, DecapodError> {
    let effective_timeout = timeout.min(std::time::Duration::from_secs(
        MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS,
    ));
    let capture = Command::new(git_program)
        .args([
            "-C",
            main_repo
                .to_str()
                .ok_or_else(|| DecapodError::PathError("invalid workspace root".into()))?,
            "worktree",
            "list",
            "--porcelain",
            "-z",
        ])
        .bounded_capture(
            ProcessLimits {
                timeout: effective_timeout,
                max_output_bytes: MAX_CHECKOUT_OBSERVE_OUTPUT_BYTES,
            },
            &Cancellation::default(),
        )
        .map_err(DecapodError::IoError)?;
    match capture.termination {
        Termination::TimedOut => Err(CheckoutObservationTimeout {
            subcommand: "worktree list --porcelain -z".to_string(),
            timeout: effective_timeout,
            is_worktree_list: true,
        }
        .to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED")),
        Termination::Exited if capture.output.status.success() => {
            String::from_utf8(capture.output.stdout).map_err(|_| {
                DecapodError::ValidationError("Non-UTF8 Git worktree inventory".into())
            })
        }
        Termination::Exited => Err(DecapodError::ValidationError(format!(
            "Failed to list git worktrees: {}",
            String::from_utf8_lossy(&capture.output.stderr)
        ))),
        other => Err(DecapodError::ValidationError(format!(
            "Failed to list git worktrees ({other:?})"
        ))),
    }
}

fn listed_worktrees(main_repo: &Path) -> Result<String, DecapodError> {
    listed_worktrees_with_git(
        Path::new("git"),
        main_repo,
        resolve_observe_checkout_timeout(),
    )
}

fn registered_worktree_paths(main_repo: &Path) -> Result<HashSet<String>, DecapodError> {
    Ok(worktree_paths(&listed_worktrees(main_repo)?)
        .map(normalize_path_for_compare)
        .collect())
}

fn resolve_worktree_candidate_path(main_repo: &Path, raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        main_repo.join(p)
    }
}

fn normalize_path_for_compare(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

#[allow(dead_code)]
fn process_is_inside_workspace(process_dir: Option<&Path>, workspace: &Path) -> bool {
    let Some(process_dir) = process_dir else {
        return false;
    };
    let process_dir =
        std::fs::canonicalize(process_dir).unwrap_or_else(|_| process_dir.to_path_buf());
    let workspace = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    process_dir.starts_with(workspace)
}

/// Build workspace container image
fn build_workspace_image(
    workspace_path: &Path,
    image_tag: &str,
    runtime: &str,
) -> Result<(), DecapodError> {
    let dockerfile_path = workspace_path
        .join(".decapod")
        .join("managed")
        .join("Dockerfile.decapod");
    let mut build = Command::new(runtime);
    build
        .arg("build")
        .arg("-t")
        .arg(image_tag)
        .arg("-f")
        .arg(dockerfile_path.to_str().unwrap_or("Dockerfile"))
        .arg("--build-arg")
        .arg(format!(
            "DECAPOD_WORKSPACE_PATH={}",
            workspace_path.display()
        ));
    if env_bool("DECAPOD_CONTAINER_LOCAL_BINARY_FALLBACK", false) {
        build
            .arg("--build-arg")
            .arg("DECAPOD_IMAGE=debian:bookworm-slim")
            .arg("--build-arg")
            .arg("DECAPOD_USE_LOCAL_BINARY=1");
    }
    let output = build
        .arg(workspace_path.to_str().unwrap_or("."))
        .bounded_output(BUILD_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecapodError::ValidationError(format!(
            "Failed to build container image: {stderr}"
        )));
    }

    Ok(())
}

pub(crate) fn container_custody_snapshot_blocker(repo_root: &Path) -> Option<Blocker> {
    let config = crate::core::db_maintenance::resolve_accepted_project_config(repo_root)
        .map(|(_, accepted, _)| accepted)
        .ok()
        .or_else(|| crate::cli::DecapodProjectConfig::load(repo_root).ok())?;
    if config.repo.effective_backend().is_cloud()
        || config.repo.effective_backend().is_state()
        || crate::core::state_runtime::is_state_project(repo_root)
        || (!config.repo.container_workspaces
            && config.custody.isolation != crate::cli::IsolationMode::Container)
    {
        return None;
    }
    container_snapshot_policy_blocker(repo_root)
}

pub(crate) fn container_snapshot_policy_blocker(worktree: &Path) -> Option<Blocker> {
    if crate::core::state_runtime::is_state_project(worktree) {
        return None;
    }
    let (code, detail) = match db_maintenance::resolve_canonical_policy(worktree) {
        Ok(policy) => {
            let (decision, code, detail) = db_maintenance::evaluate_capability_decision(
                &policy,
                DbMaintenanceCapability::Backup,
                None,
            );
            if decision == CapabilityDecision::Allowed {
                return None;
            }
            (code, detail)
        }
        Err(error) => error,
    };
    Some(Blocker {
        kind: BlockerKind::Unauthorized,
        message: format!("WORKSPACE_CONTAINER_SNAPSHOT_DENIED ({code}): {detail}"),
        resolve_hint: "Keep the claim and worktree. For a committed local candidate use decapod auto container run --headless --local-only --candidate <full-oid> --branch <task-branch> --agent <agent> --task-id <task-id> --cmd 'decapod docs ingest >/dev/null && decapod session acquire >/dev/null && decapod validate --format json' from the retained worktree. This uses the existing shared local store without a backup. Do not change backup permissions.".to_string(),
    })
}

/// Build a repeatable launch hint without opening the host's live WAL in the VM.
/// Shell quoting and runtime mount parsing are separate boundaries: reject path
/// delimiters that Docker/Podman would otherwise reinterpret inside mount flags.
pub fn container_workspace_launch_command(
    main_repo: &Path,
    worktree: &Path,
    runtime: &str,
    image_tag: &str,
    invocation: &str,
) -> Result<String, DecapodError> {
    fn mount_path(path: &Path) -> Result<&str, DecapodError> {
        path.to_str()
            .filter(|value| {
                path.is_absolute()
                    && !value.chars().any(|c| c.is_control() || matches!(c, ':' | ',' | '"'))
            })
            .ok_or_else(|| DecapodError::ValidationError(format!(
                "CONTAINER_STORE_PATH_UNSUPPORTED: '{}' must be an absolute UTF-8 path without colons, commas, double quotes, or control characters. Use a repository path supported by Docker/Podman mount arguments and retry.",
                path.display()
            )))
    }

    let repo = mount_path(main_repo)?;
    let workspace = mount_path(worktree)?;
    if crate::core::state_runtime::is_state_project(main_repo)
        || crate::core::state_runtime::is_state_project(worktree)
    {
        let target = crate::core::state_runtime::resolve_target_for_project(main_repo)?;
        let state_repo = mount_path(&target.local_state_dir)?;
        return Ok(format!(
            "{runtime} run --rm -it --label org.decapod.managed=workspace --label {workspace_label} --label {invocation_label} -e DECAPOD_CONTAINER=1 -v {repo_mount} -v {state_mount} -w {workspace} {image} bash",
            runtime = shell_quote(runtime),
            workspace_label = shell_quote(&format!("org.decapod.workspace.path={workspace}")),
            invocation_label = shell_quote(&format!("org.decapod.invocation={invocation}")),
            repo_mount = shell_quote(&format!("{repo}:{repo}")),
            state_mount = shell_quote(&format!("{state_repo}:{state_repo}")),
            workspace = shell_quote(workspace),
            image = shell_quote(image_tag),
        ));
    }
    let store_root = main_repo.join(".decapod").join("data");
    let store_root = mount_path(&store_root)?;
    // mktemp runs when the hint is executed, not when it is printed. Each
    // invocation owns a fresh directory, even if the same hint is run twice.
    let snapshot_template = worktree.join(".decapod/backups/container-store.XXXXXX");
    let snapshot_template = mount_path(&snapshot_template)?;
    let cleanup = "result_code=$?; trap - EXIT; rm -f -- \"$snapshot_dir/decapod.db\"; rmdir -- \"$snapshot_dir\"; exit \"$result_code\"";
    Ok(format!(
        "( cd {workspace} && test ! -L .decapod && test ! -L .decapod/backups && mkdir -p -m 700 .decapod/backups || exit; snapshot_dir=$(mktemp -d {snapshot_template}) || exit; trap {cleanup} EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; decapod data database backup --destination \"$snapshot_dir/decapod.db\" && {runtime} run --rm -it --label org.decapod.managed=workspace --label {workspace_label} --label {invocation_label} -e DECAPOD_CONTAINER=1 -v {repo_mount} --mount \"type=bind,src=$snapshot_dir/decapod.db,dst=/tmp/decapod-store.db,readonly\" --tmpfs {store_tmpfs} -w {workspace} {image} sh -lc {seed_command} )",
        workspace = shell_quote(workspace),
        snapshot_template = shell_quote(snapshot_template),
        cleanup = shell_quote(cleanup),
        runtime = shell_quote(runtime),
        repo_mount = shell_quote(&format!("{repo}:{repo}")),
        workspace_label = shell_quote(&format!("org.decapod.workspace.path={workspace}")),
        invocation_label = shell_quote(&format!("org.decapod.invocation={invocation}")),
        store_tmpfs = shell_quote(&format!("{store_root}:rw,nosuid,nodev,mode=0700")),
        image = shell_quote(image_tag),
        seed_command = shell_quote(&format!(
            "mkdir -p -m 700 {store_root}/workspace-leases && cp -- /tmp/decapod-store.db {store_root}/decapod.db && exec bash",
            store_root = shell_quote(store_root),
        )),
    ))
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn env_bool(name: &str, default_value: bool) -> bool {
    match env::var(name) {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default_value,
    }
}

/// Host checkout that owns a canonical `.decapod/workspaces/<name>` path.
///
/// Local-clone workspaces have their own `.git`, so `git-common-dir` cannot
/// see the parent. Walk path components instead (GitHub #1259).
pub fn host_repo_from_canonical_workspace(path: &Path) -> Option<PathBuf> {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let comps: Vec<_> = canon.components().collect();
    for i in 0..comps.len().saturating_sub(1) {
        if comps[i].as_os_str() == ".decapod" && comps[i + 1].as_os_str() == "workspaces" {
            let mut host = PathBuf::new();
            for component in &comps[..i] {
                host.push(component);
            }
            if host.as_os_str().is_empty() {
                return None;
            }
            return Some(host);
        }
    }
    None
}

/// Newest workspace directory whose name contains the task id (either ULID
/// form). Used so `--artifact` can resolve against the worktree that owns
/// the claim even when the command is run from the parent checkout.
pub fn find_workspace_for_task(host_repo: &Path, task_id: &str) -> Option<PathBuf> {
    let workspaces = host_repo.join(".decapod").join("workspaces");
    let entries = std::fs::read_dir(&workspaces).ok()?;
    let hyphenated = task_id.replace('_', "-");
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path.file_name()?.to_string_lossy();
        if name.contains(task_id) || name.contains(&hyphenated) {
            let modified = path
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            matches.push((modified, path));
        }
    }
    matches
        .into_iter()
        .max_by_key(|(modified, _)| *modified)
        .map(|(_, path)| path)
}

/// Host-local observation, never a cloud repository authorization target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckoutIdentity {
    pub repository_id: String,
    pub worktree_id: String,
    pub branch: String,
    pub registered: bool,
}

impl CheckoutIdentity {
    fn unknown() -> Self {
        Self {
            repository_id: String::new(),
            worktree_id: String::new(),
            branch: String::new(),
            registered: false,
        }
    }
}

fn git_capture_checkout_probe(
    git_program: &Path,
    path: &Path,
    args: &[&str],
    timeout: std::time::Duration,
    is_worktree_list: bool,
) -> Result<Option<String>, CheckoutObservationTimeout> {
    let effective_timeout = timeout.min(std::time::Duration::from_secs(
        MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS,
    ));
    let capture = match Command::new(git_program)
        .arg("-C")
        .arg(path)
        .args(args)
        .bounded_capture(
            ProcessLimits {
                timeout: effective_timeout,
                max_output_bytes: MAX_CHECKOUT_OBSERVE_OUTPUT_BYTES,
            },
            &Cancellation::default(),
        ) {
        Ok(capture) => capture,
        Err(_) => return Ok(None),
    };
    match capture.termination {
        Termination::TimedOut => Err(CheckoutObservationTimeout {
            subcommand: args.join(" "),
            timeout: effective_timeout,
            is_worktree_list,
        }),
        Termination::Exited if capture.output.status.success() => {
            if is_worktree_list {
                Ok(String::from_utf8(capture.output.stdout).ok())
            } else {
                Ok(Some(
                    String::from_utf8_lossy(&capture.output.stdout)
                        .trim()
                        .to_string(),
                ))
            }
        }
        _ => Ok(None),
    }
}

fn git_output(path: &Path, args: &[&str]) -> Option<String> {
    git_capture_checkout_probe(
        Path::new("git"),
        path,
        args,
        resolve_observe_checkout_timeout(),
        false,
    )
    .ok()
    .flatten()
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let meta = std::fs::symlink_metadata(&canonical).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        None
    } else {
        Some(canonical)
    }
}

fn directory_identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::symlink_metadata(path).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn worktree_paths(listed: &str) -> impl Iterator<Item = &Path> {
    listed
        .split('\0')
        .filter_map(|field| field.strip_prefix("worktree ").map(Path::new))
}

fn registered_worktree_with_git(
    git_program: &Path,
    repo: &Path,
    canonical: &Path,
    timeout: std::time::Duration,
) -> Result<bool, CheckoutObservationTimeout> {
    let Some(listed) = git_capture_checkout_probe(
        git_program,
        repo,
        &["worktree", "list", "--porcelain", "-z"],
        timeout,
        true,
    )?
    else {
        return Ok(false);
    };
    Ok(worktree_paths(&listed).any(|path| path.canonicalize().is_ok_and(|p| p == canonical)))
}

fn checkout_id_with_git(
    git_program: &Path,
    canonical: &Path,
    device: u64,
    inode: u64,
    timeout: std::time::Duration,
) -> Result<Option<String>, CheckoutObservationTimeout> {
    let Some(git_dir) = git_capture_checkout_probe(
        git_program,
        canonical,
        &["rev-parse", "--absolute-git-dir"],
        timeout,
        false,
    )?
    else {
        return Ok(None);
    };
    let Some(created) = std::fs::metadata(canonical)
        .ok()
        .map(|meta| meta.created().ok())
    else {
        return Ok(None);
    };
    Ok(Some(format!("{device}:{inode}:{created:?}:{git_dir}")))
}

fn checkout_id(canonical: &Path, device: u64, inode: u64) -> Option<String> {
    let git_dir = git_output(canonical, &["rev-parse", "--absolute-git-dir"])?;
    let created = std::fs::metadata(canonical).ok()?.created().ok();
    Some(format!("{device}:{inode}:{created:?}:{git_dir}"))
}

/// Fail-closed check for whether `target_worktree_id` still corresponds to a
/// live, on-disk Git-registered worktree of `main_repo`. If Git worktree
/// inspection itself is unavailable, return `true` so a transient failure
/// never evicts an active checkout binding.
pub(crate) fn is_registered_worktree_id(main_repo: &Path, target_worktree_id: &str) -> bool {
    let Ok(listed) = listed_worktrees(main_repo) else {
        return true;
    };
    // The inventory is already authoritative for membership. Only a matching
    // physical directory needs a Git lookup for the rest of the identity.
    worktree_paths(&listed).any(|path| {
        let canonical = match path.canonicalize() {
            Ok(path) => path,
            Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
        };
        let Some((device, inode)) = directory_identity(&canonical) else {
            return true;
        };
        target_worktree_id.starts_with(&format!("{device}:{inode}:"))
            && checkout_id(&canonical, device, inode).is_none_or(|id| id == target_worktree_id)
    })
}

fn observe_checkout_with_git(
    git_program: &Path,
    path: &Path,
    timeout: std::time::Duration,
) -> Result<CheckoutIdentity, CheckoutObservationTimeout> {
    let Some(canonical) = canonical_dir(path) else {
        return Ok(CheckoutIdentity::unknown());
    };
    let Some((device, inode)) = directory_identity(&canonical) else {
        return Ok(CheckoutIdentity::unknown());
    };
    let Some(common) = git_capture_checkout_probe(
        git_program,
        &canonical,
        &["rev-parse", "--git-common-dir"],
        timeout,
        false,
    )?
    else {
        return Ok(CheckoutIdentity::unknown());
    };
    let Some(worktree_id) = checkout_id_with_git(git_program, &canonical, device, inode, timeout)?
    else {
        return Ok(CheckoutIdentity::unknown());
    };
    let common_path = if Path::new(&common).is_absolute() {
        PathBuf::from(&common)
    } else {
        canonical.join(&common)
    };
    let Ok(repository) = std::fs::canonicalize(&common_path) else {
        return Ok(CheckoutIdentity::unknown());
    };
    let registered = registered_worktree_with_git(git_program, &canonical, &canonical, timeout)?;
    let branch = git_capture_checkout_probe(
        git_program,
        &canonical,
        &["branch", "--show-current"],
        timeout,
        false,
    )?
    .unwrap_or_default();
    Ok(CheckoutIdentity {
        repository_id: repository.display().to_string(),
        worktree_id,
        branch,
        registered,
    })
}

/// Observe a checkout while surfacing bounded Git timeouts distinctly as
/// `CheckoutObservationTimeout` (`TIMEOUT_UNDER_LOAD`) instead of silently
/// misclassifying them as unregistered checkouts or checkout drift (#2908).
pub(crate) fn observe_checkout_checked(
    path: &Path,
) -> Result<CheckoutIdentity, CheckoutObservationTimeout> {
    observe_checkout_with_git(Path::new("git"), path, resolve_observe_checkout_timeout())
}

/// Observe a checkout. Aliases resolve to the same physical identity;
/// missing paths, unregistered checkouts, and timed-out probes fail closed.
pub fn observe_checkout(path: &Path) -> CheckoutIdentity {
    observe_checkout_checked(path).unwrap_or_else(|_| CheckoutIdentity::unknown())
}

// Avoid two Git subprocesses per backend check in standalone projects.
// Recheck on every call so a later init or worktree attachment is visible.
// A gitfile, bare repository, explicit Git environment or uncertain filesystem
// result must still go through Git's own discovery.
pub(crate) fn git_discovery_needed(root: &Path) -> bool {
    if root.to_str().is_none()
        || ["GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
    {
        return true;
    }
    let Ok(root) = root.canonicalize() else {
        return true;
    };
    root.ancestors().any(|dir| {
        [".git", "HEAD"].iter().any(|marker| {
            !matches!(std::fs::symlink_metadata(dir.join(marker)), Err(err) if err.kind() == std::io::ErrorKind::NotFound)
        })
    })
}

pub fn get_main_repo_root(current_dir: &Path) -> Result<PathBuf, DecapodError> {
    if let Some(host) = host_repo_from_canonical_workspace(current_dir) {
        return Ok(host);
    }
    if !git_discovery_needed(current_dir) {
        return Err(DecapodError::ValidationError(
            "Not in a git repository".to_string(),
        ));
    }
    let output = Command::new("git")
        .args([
            "-C",
            current_dir.to_str().unwrap_or("."),
            "rev-parse",
            "--git-common-dir",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !output.status.success() {
        // Not in a worktree, return current toplevel
        return get_repo_root(current_dir);
    }

    let common_dir = String::from_utf8_lossy(&output.stdout).trim().to_string();

    // Canonicalize to handle relative paths from git
    let common_path = if Path::new(&common_dir).is_absolute() {
        PathBuf::from(common_dir)
    } else {
        current_dir.join(common_dir)
    };

    let common_path = std::fs::canonicalize(&common_path).unwrap_or(common_path);

    // If common_path ends in .git, the root is its parent
    if common_path.file_name().and_then(|n| n.to_str()) == Some(".git") {
        return Ok(common_path.parent().unwrap_or(&common_path).to_path_buf());
    }

    Ok(common_path)
}

/// Discover the Decapod repository root by searching upwards from a directory.
///
/// If `start_dir` is None, it starts from the current working directory.
pub fn discover_repo_root(start_dir: Option<&Path>) -> Result<PathBuf, DecapodError> {
    let start = match start_dir {
        Some(p) => p.to_path_buf(),
        None => std::env::current_dir()?,
    };
    get_repo_root(&start)
}

fn get_repo_root(start_dir: &Path) -> Result<PathBuf, DecapodError> {
    let output = Command::new("git")
        .args([
            "-C",
            start_dir.to_str().unwrap_or("."),
            "rev-parse",
            "--show-toplevel",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !output.status.success() {
        return Err(DecapodError::ValidationError(
            "Not in a git repository".to_string(),
        ));
    }

    Ok(PathBuf::from(
        String::from_utf8_lossy(&output.stdout).trim(),
    ))
}

pub(crate) fn is_branch_protected(branch: &str) -> bool {
    let branch_lower = branch.to_lowercase();
    for pattern in PROTECTED_PATTERNS {
        if let Some(prefix) = pattern.strip_suffix("/*") {
            if branch_lower.starts_with(prefix) {
                return true;
            }
        } else if branch_lower == *pattern {
            return true;
        }
    }
    false
}

/// Resolve the repository base branch used by workspace and publication paths.
pub fn resolve_base_branch(repo_root: &Path, explicit: Option<&str>) -> String {
    explicit
        .filter(|branch| !branch.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            crate::core::db_maintenance::resolve_accepted_project_config(repo_root)
                .ok()
                .and_then(|(_main_root, config, _unmerged)| config.repo.base_branch)
                .filter(|branch| !branch.trim().is_empty())
        })
        .or_else(|| {
            let main_root =
                get_main_repo_root(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
            let on_worktree =
                std::fs::canonicalize(repo_root).ok() != std::fs::canonicalize(&main_root).ok();
            if on_worktree {
                detect_base_branch(&main_root)
            } else {
                crate::cli::DecapodProjectConfig::load(repo_root)
                    .ok()
                    .and_then(|config| config.repo.base_branch)
                    .filter(|branch| !branch.trim().is_empty())
            }
        })
        .or_else(|| detect_base_branch(repo_root))
        .unwrap_or_else(|| "master".to_string())
}

/// Resolve a git ref usable in `git diff` / `git show` for the configured base.
///
/// Prefers `origin/<branch>` when the remote-tracking ref exists, otherwise the
/// local branch tip. Returns `None` when neither is available.
pub fn base_ref_for_branch(repo_root: &Path, branch: &str) -> Option<String> {
    let remote_ref = format!("refs/remotes/origin/{branch}");
    if git_ref_exists(repo_root, &remote_ref) {
        return Some(format!("origin/{branch}"));
    }
    let local_ref = format!("refs/heads/{branch}");
    git_ref_exists(repo_root, &local_ref).then(|| branch.to_string())
}

/// Best-effort `git fetch origin <base>` so workspace snapshots can start from
/// the remote tip rather than a stale local protected branch (GitHub #1259).
pub fn fetch_base_branch_best_effort(repo_root: &Path, base_branch: &str) {
    let dir = repo_root.to_str().unwrap_or(".");
    let _ = Command::new("git")
        .args([
            "-C",
            dir,
            "fetch",
            "--no-tags",
            "--update-head-ok",
            "origin",
            base_branch,
        ])
        .bounded_output(CONTROL_TIMEOUT);
}

/// SHA of the preferred workspace start point: `origin/<base>` after a
/// best-effort fetch, else the local base branch tip.
pub fn preferred_base_oid(repo_root: &Path, base_branch: &str) -> Option<String> {
    fetch_base_branch_best_effort(repo_root, base_branch);
    let dir = repo_root.to_str().unwrap_or(".");
    for candidate in [format!("origin/{base_branch}"), base_branch.to_string()] {
        let output = Command::new("git")
            .args(["-C", dir, "rev-parse", "--verify", &candidate])
            .bounded_output(CONTROL_TIMEOUT)
            .ok()?;
        if output.status.success() {
            let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !oid.is_empty() {
                return Some(oid);
            }
        }
    }
    None
}

fn git_ref_exists(repo_root: &Path, git_ref: &str) -> bool {
    Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "show-ref",
            "--verify",
            "--quiet",
            git_ref,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .bounded_output(CONTROL_TIMEOUT)
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Check whether the current branch can merge the selected base without conflicts.
///
/// This is read-only: `git merge-tree` computes the result without changing the
/// worktree or index. A missing local base ref fails closed with setup guidance.
pub fn check_merge_conflicts(repo_root: &Path, base_branch: &str) -> Result<(), DecapodError> {
    let head_branch = current_branch(repo_root)?;
    check_merge_conflicts_for_branch(repo_root, base_branch, &head_branch)
}

/// Check a named local branch against the configured base without checking it out.
///
/// Uses a disposable scratch `GIT_OBJECT_DIRECTORY` via
/// [`crate::core::workspace_reconcile::preview_branch_reconciliation`] so the
/// repository's object store, index, and worktree stay intact, and classifies
/// each conflicting path by its reconciliation family.
pub fn check_merge_conflicts_for_branch(
    repo_root: &Path,
    base_branch: &str,
    head_branch: &str,
) -> Result<(), DecapodError> {
    let preview = crate::core::workspace_reconcile::preview_branch_reconciliation(
        repo_root,
        base_branch,
        head_branch,
    )?;
    if preview.conflicts.is_empty() {
        return Ok(());
    }
    Err(crate::core::workspace_reconcile::format_preflight_conflict_error(&preview))
}

fn current_branch(repo_root: &Path) -> Result<String, DecapodError> {
    let output = Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "branch",
            "--show-current",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "failed determining current branch: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if branch.is_empty() {
        return Err(DecapodError::ValidationError(
            "Cannot preflight merge conflicts from a detached HEAD".to_string(),
        ));
    }
    Ok(branch)
}

/// Detect the repository's base branch from local Git metadata.
///
/// `origin/HEAD` is the strongest local signal because it is set from the
/// remote's advertised default branch. A protected checked-out branch and
/// existing local main/master refs provide deterministic offline fallbacks.
pub fn detect_base_branch(repo_root: &Path) -> Option<String> {
    let symbolic_head = Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()
        .filter(|output| output.status.success())
        .map(|output| clean_branch_name(String::from_utf8_lossy(&output.stdout).trim()).to_string())
        .filter(|branch| !branch.is_empty());
    if symbolic_head.is_some() {
        return symbolic_head;
    }

    let current_branch = get_current_branch(repo_root).ok();
    if let Some(branch) = current_branch.filter(|branch| is_branch_protected(branch)) {
        return Some(branch);
    }

    for branch in ["main", "master"] {
        let reference = format!("refs/heads/{branch}");
        let exists = Command::new("git")
            .args([
                "-C",
                repo_root.to_str().unwrap_or("."),
                "show-ref",
                "--verify",
                "--quiet",
                &reference,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .bounded_output(CONTROL_TIMEOUT)
            .map(|output| output.status.success())
            .unwrap_or(false);
        if exists {
            return Some(branch.to_string());
        }
    }

    None
}

fn clean_branch_name(name: &str) -> &str {
    let mut s = name.trim();
    if s.starts_with('*') {
        s = s[1..].trim();
    }
    if let Some(suffix) = s.strip_prefix("remotes/origin/") {
        s = suffix;
    } else if let Some(suffix) = s.strip_prefix("remotes/") {
        s = suffix;
    } else if let Some(suffix) = s.strip_prefix("origin/") {
        s = suffix;
    }
    s
}

#[allow(dead_code)]
fn is_commit_in_protected_branch(main_repo: &Path, commit_hash: &str) -> bool {
    let output = Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "branch",
            "-a",
            "--contains",
            commit_hash,
        ])
        .bounded_output(CONTROL_TIMEOUT);

    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let clean = clean_branch_name(line);
        if is_branch_protected(clean) {
            return true;
        }
    }
    false
}

fn is_external_tracker_config(repo_root: &Path) -> bool {
    let main_repo = get_main_repo_root(repo_root).unwrap_or_else(|_| repo_root.to_path_buf());
    let config_path = main_repo.join(".decapod").join("config.toml");
    if !config_path.exists() {
        return false;
    }
    match std::fs::read_to_string(config_path) {
        Ok(content) => content.contains("external_tracker = true"),
        Err(_) => false,
    }
}

pub(crate) fn get_current_branch(repo_root: &Path) -> Result<String, DecapodError> {
    let output = Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "branch",
            "--show-current",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if branch.is_empty() {
        // Fallback for detached HEAD
        let output = Command::new("git")
            .args([
                "-C",
                repo_root.to_str().unwrap_or("."),
                "rev-parse",
                "--short",
                "HEAD",
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        return Ok(format!(
            "detached-{}",
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    Ok(branch)
}

pub fn is_worktree(repo_root: &Path) -> Result<bool, DecapodError> {
    let output = Command::new("git")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "rev-parse",
            "--git-dir",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    let git_dir = String::from_utf8_lossy(&output.stdout).trim().to_string();
    // In a worktree, git-dir is usually <main-repo>/.git/worktrees/<name>
    // A local-clone workspace under .decapod/workspaces is also treated as a worktree context
    Ok(git_dir.contains("/worktrees/") || is_canonical_decapod_workspace_path(repo_root))
}

/// True when `path` (or any non-OS-root ancestor component) is a symbolic link,
/// or when the process's `PWD` env var aliases `path` through a symbolic link.
///
/// macOS top-level system symlinks (`/tmp`, `/var`, `/etc` -> `/private/*`) are
/// skipped so standard temporary and host directories are never falsely flagged.
pub fn has_symlink_alias(path: &Path) -> bool {
    if path_contains_non_system_symlink(path) {
        return true;
    }
    if let Ok(pwd) = std::env::var("PWD") {
        let pwd_path = Path::new(&pwd);
        if path_contains_non_system_symlink(pwd_path)
            && std::fs::canonicalize(pwd_path).ok() == std::fs::canonicalize(path).ok()
        {
            return true;
        }
    }
    false
}

fn path_contains_non_system_symlink(path: &Path) -> bool {
    let mut accum = PathBuf::new();
    for comp in path.components() {
        accum.push(comp);
        if matches!(
            comp,
            std::path::Component::RootDir | std::path::Component::Prefix(_)
        ) {
            continue;
        }
        #[cfg(target_os = "macos")]
        if matches!(accum.to_str(), Some("/tmp" | "/var" | "/etc")) {
            continue;
        }
        if let Ok(meta) = std::fs::symlink_metadata(&accum)
            && meta.file_type().is_symlink()
        {
            return true;
        }
    }
    false
}

/// True when `path` is a Decapod-owned isolated workspace.
///
/// Walks path components for `.decapod/workspaces` so a stray filename or
/// environment variable cannot impersonate custody. GitHub #1255.
pub fn is_canonical_decapod_workspace_path(path: &Path) -> bool {
    let mut saw_decapod = false;
    for comp in path.components() {
        let seg = comp.as_os_str().to_string_lossy();
        if seg == ".decapod" {
            saw_decapod = true;
            continue;
        }
        if saw_decapod && seg == "workspaces" {
            return true;
        }
        saw_decapod = false;
    }
    false
}

/// Returns the verified `externally_provisioned` authoring binding for `path`
/// when `path` is a registered, non-main, non-protected external Git worktree
/// whose live `repository_id` and `branch` match its explicit binding (#2215).
pub fn verified_external_authoring_binding(path: &Path) -> Option<todo::AuthoringBindingInfo> {
    if has_symlink_alias(path) {
        return None;
    }
    let toplevel = git_toplevel(path).ok()??;
    if has_symlink_alias(&toplevel) {
        return None;
    }
    let observed = observe_checkout(&toplevel);
    if !observed.registered || observed.branch.is_empty() || is_branch_protected(&observed.branch) {
        return None;
    }
    let main = get_main_repo_root(&toplevel).ok()?;
    let is_main = std::fs::canonicalize(&toplevel)
        .ok()
        .zip(std::fs::canonicalize(&main).ok())
        .is_some_and(|(candidate, main_dir)| candidate == main_dir);
    if is_main {
        return None;
    }
    let expected_git = std::fs::canonicalize(main.join(".git")).ok()?;
    if expected_git.to_string_lossy() != observed.repository_id {
        return None;
    }
    let store_root = main.join(".decapod").join("data");
    let binding = todo::lookup_authoring_binding(&store_root, &toplevel).ok()??;
    if binding.ownership_kind != todo::OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
        || binding.repository_id != observed.repository_id
        || binding.branch != observed.branch
    {
        return None;
    }
    Some(binding)
}

/// True when `path` holds a verified `externally_provisioned` authoring binding (#2215).
pub fn has_verified_external_authoring_binding(path: &Path) -> bool {
    verified_external_authoring_binding(path).is_some()
}

/// Unified admitted isolated workspace predicate (#2215):
/// `true` for canonical Decapod-managed workspaces under `.decapod/workspaces/*`
/// or explicitly attached externally provisioned Git worktrees.
/// Strictly `false` for main repo checkouts, protected branches, symlink aliases,
/// and unattached external worktrees.
pub fn is_admitted_isolated_workspace(path: &Path) -> bool {
    if has_symlink_alias(path) {
        return false;
    }
    if is_canonical_decapod_workspace_path(path) {
        return true;
    }
    has_verified_external_authoring_binding(path)
}

/// Resolve the actual Git worktree root (`rev-parse --show-toplevel`).
///
/// Returns `None` when `start_dir` is not inside a Git repository. Callers
/// that mutate projections must not fall back to `DECAPOD_WORKSPACE` or the
/// current branch name.
pub fn git_toplevel(start_dir: &Path) -> Result<Option<PathBuf>, DecapodError> {
    match get_repo_root(start_dir) {
        Ok(path) => Ok(Some(path)),
        Err(DecapodError::ValidationError(message))
            if message.contains("Not in a git repository") =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn projection_workspace_required(toplevel: &Path) -> DecapodError {
    DecapodError::ValidationError(format!(
        "AUTOREMEDIABLE_VALIDATION_ERROR code=workspace_required severity=transient auto_remediable=true audience=agent agent_action=\"Run `decapod todo claim --id <task-id>` then `decapod workspace ensure`, cd into the reported `.decapod/workspaces/*` path, and retry. Do not mutate, stash, or reset files in the protected root checkout.\" user_note=\"Managed spec projections may be written only inside the claimed isolated Decapod workspace.\"\nworkspace_required: refusing to mutate `.decapod/managed/specs/*` outside an isolated Decapod workspace (git toplevel: {}). Protected root main/master checkouts stay untouched.",
        toplevel.display()
    ))
}

/// Fail closed unless `project_root`'s Git toplevel is a claimed isolated
/// Decapod workspace. Tests may set `DECAPOD_VALIDATE_SKIP_GIT_GATES`.
///
/// Non-git directories (scaffold fixtures) are allowed so `decapod init` and
/// unit tests can still write specs. GitHub #1255.
pub fn ensure_isolated_workspace_for_projection_mutation(
    project_root: &Path,
) -> Result<(), DecapodError> {
    if std::env::var("DECAPOD_VALIDATE_SKIP_GIT_GATES").is_ok() {
        return Ok(());
    }

    let Some(toplevel) = git_toplevel(project_root)? else {
        return Ok(());
    };

    if !is_admitted_isolated_workspace(&toplevel) {
        return Err(projection_workspace_required(&toplevel));
    }

    let status = get_workspace_status(&toplevel)?;
    if status.git.is_protected || status.git.is_main_repo || !status.git.in_worktree {
        return Err(projection_workspace_required(&toplevel));
    }
    Ok(())
}

fn has_local_modifications(repo_root: &Path) -> Result<bool, DecapodError> {
    let output = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "-C",
            repo_root.to_str().unwrap_or("."),
            "status",
            "--porcelain",
            "-z",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut saw_non_ignorable = false;
    for entry in stdout.split('\0').filter(|entry| !entry.is_empty()) {
        if entry.len() < 4 {
            continue;
        }
        let path = &entry[3..];
        if path == ".decapod/OVERRIDE.md" {
            continue;
        }
        saw_non_ignorable = true;
        break;
    }

    Ok(saw_non_ignorable)
}

fn sanitize_agent_id(agent_id: &str) -> String {
    agent_id
        .to_lowercase()
        .replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "-")
        .replace("--", "-")
        .trim_matches('-')
        .to_string()
}

fn sanitize_todo_component(todo_id: &str) -> String {
    todo_id
        .to_lowercase()
        .replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "-")
        .replace("--", "-")
        .trim_matches('-')
        .to_string()
}

fn build_todo_scope_component(todo_refs: &[AssignedTodoRef]) -> String {
    if todo_refs.is_empty() {
        return "todo-unassigned".to_string();
    }
    let head = sanitize_todo_component(&todo_refs[0].hash);
    if todo_refs.len() == 1 {
        return format!("todo-{head}");
    }
    format!("todo-{}-plus-{}", head, todo_refs.len() - 1)
}

fn build_generated_branch_scope(todo_refs: &[AssignedTodoRef]) -> String {
    let scope = build_todo_scope_component(todo_refs);
    // The compact hash is a ULID prefix and can identify several recent tasks.
    // Assigned tasks are sorted before generation: bind the primary one exactly
    // so a later claim cannot reinterpret this branch's intent or ownership.
    match todo_refs.first() {
        Some(primary) => format!("{scope}-{}", sanitize_todo_component(&primary.id)),
        None => scope,
    }
}

pub(crate) fn branch_names_task(branch: &str, id: &str, hash: &str) -> bool {
    branch_contains_any_todo_id_or_hash(
        branch,
        &[AssignedTodoRef {
            id: id.to_owned(),
            hash: hash.to_owned(),
        }],
    )
}

fn branch_contains_any_todo_id_or_hash(branch: &str, todo_refs: &[AssignedTodoRef]) -> bool {
    let branch_lower = branch.to_lowercase();
    let embedded_ids: Vec<_> = extract_task_ids_from_branch(branch)
        .into_iter()
        .filter(|id| {
            id.rsplit_once('_')
                .is_some_and(|(_, suffix)| suffix.len() > 6)
        })
        .collect();
    if !embedded_ids.is_empty() {
        return todo_refs
            .iter()
            .any(|todo| embedded_ids.contains(&todo.id.to_lowercase()));
    }
    todo_refs.iter().any(|todo| {
        let id = &todo.id;
        let id_lower = id.to_lowercase();
        let id_sanitized = sanitize_todo_component(id);
        let hash_lower = todo.hash.to_lowercase();
        branch_lower.contains(&id_lower)
            || branch_lower.contains(&id_sanitized)
            || (!hash_lower.is_empty()
                && branch_lower
                    .split(['/', '-', '_'])
                    .any(|part| part == hash_lower))
    })
}

fn get_assigned_open_tasks(
    repo_root: &Path,
    agent_id: &str,
) -> Result<Vec<AssignedTodoRef>, DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let store_root = main_repo.join(".decapod").join("data");
    let mut tasks = todo::list_tasks(
        &store_root,
        Some("open".to_string()),
        None,
        None,
        None,
        None,
    )?;
    tasks.retain(|t| t.assigned_to == agent_id);
    let mut refs: Vec<AssignedTodoRef> = tasks
        .into_iter()
        .map(|t| AssignedTodoRef {
            id: t.id,
            hash: t.hash,
        })
        .collect();
    refs.sort_by(|a, b| a.id.cmp(&b.id));
    refs.dedup_by(|a, b| a.id == b.id);
    Ok(refs)
}

fn render_todo_refs(todo_refs: &[AssignedTodoRef]) -> String {
    todo_refs
        .iter()
        .map(|t| format!("{} ({})", t.id, t.hash))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Explicit delivery qualification tier distinguishing local candidate proof,
/// pure-Git remote publication, and forge-admitted PR verification (#2216).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryTier {
    /// Local repository proof only (`canonical_local_target = true`).
    /// No remote push, no forge admission.
    #[default]
    LocalVerified,
    /// Pure-Git remote publication verified by exact remote ref readback (`git push` + `verify_remote`).
    /// Does not assert forge PR admission, branch protection, or hosted CI.
    GitPublished,
    /// GitHub/forge remote with independently verified PR admission and remote ref readback.
    ForgeAdmitted,
}

impl DeliveryTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalVerified => "local_verified",
            Self::GitPublished => "git_published",
            Self::ForgeAdmitted => "forge_admitted",
        }
    }
}

/// Result from publishing a workspace
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PublishResult {
    /// Branch that was published
    pub branch: String,
    /// Commit hash of the published changes
    pub commit_hash: String,
    /// Remote URL the branch was pushed to
    pub remote_url: String,
    /// PR URL if one was created or reused
    pub pr_url: Option<String>,
    /// True when an existing matching open PR was reused rather than newly created (#1064).
    #[serde(default)]
    pub pr_reused: bool,
    /// Publication mode executed (`full` or `governance-only`).
    #[serde(default)]
    pub mode: crate::cli::WorkspacePublishMode,
    /// Delivery qualification tier established (`local_verified`, `git_published`, or `forge_admitted`).
    #[serde(default)]
    pub delivery_tier: DeliveryTier,
    /// Exact pushed commit and final remote diff were read back.
    #[serde(default)]
    pub remote_verified: bool,
    /// Exact pushed branch commit was independently verified on the Git remote.
    #[serde(default)]
    pub git_published: bool,
    /// A reviewed forge independently admitted and verified the pull request.
    /// Never true for local-only or non-GitHub pure-Git remotes.
    #[serde(default)]
    pub forge_admitted: bool,
    /// A matching open PR and its complete diff were verified at admission.
    /// This observation does not authorize a later merge or survive head/base drift.
    #[serde(default)]
    pub pr_verified: bool,
    /// Non-blocking publication limitations; never substitutes for failed proof.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Options for governed workspace publication and dry-run planning (#1064).
#[derive(Debug, Clone, Default)]
pub struct PublishOptions {
    pub title: Option<String>,
    pub description: Option<String>,
    pub target_pr: Option<u64>,
    pub target_branch: Option<String>,
    pub mode: crate::cli::WorkspacePublishMode,
    pub dry_run: bool,
}

/// Non-mutating structured dry-run plan returned by `decapod workspace publish --dry-run` (#1064).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishDryRunPlan {
    pub schema_version: String,
    pub dry_run: bool,
    pub mode: crate::cli::WorkspacePublishMode,
    pub branch: String,
    pub base_branch: String,
    pub remote_url: String,
    pub local_head: String,
    pub remote_head: Option<String>,
    pub divergence: String,
    pub target_pr: Option<serde_json::Value>,
    pub action: String,
    pub changed_paths: Vec<String>,
    pub governance_only_valid: bool,
    pub disallowed_paths: Vec<String>,
    pub blockers: Vec<serde_json::Value>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublishRemote {
    name: String,
    url: String,
}

fn is_network_remote_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with("file://")
    {
        return false;
    }

    trimmed.contains("://") || trimmed.starts_with("git@")
}

pub(crate) fn is_github_remote_url(url: &str) -> bool {
    github_repo_slug(url).is_some()
}

pub(crate) fn is_local_filesystem_remote_url(url: &str) -> bool {
    !is_network_remote_url(url)
}

/// Remove ambient Git repository and configuration override variables from a
/// child `git` command and pin `GIT_CONFIG_COUNT=0` so read-only readiness and
/// remote inspection helpers cannot be redirected or broken by ambient harness
/// config (such as `safe.bareRepository=explicit` when inspecting a bare local
/// delivery remote).
fn scrub_ambient_git_overrides(command: &mut Command) {
    const OVERRIDES: &[&str] = &[
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_EXEC_PATH",
        "GIT_NAMESPACE",
        "GIT_REPLACE_REF_BASE",
        "GIT_GRAFT_FILE",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    ];
    for key in OVERRIDES {
        command.env_remove(key);
    }
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_CONFIG_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null");
}

fn is_bare_git_repository(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let Some(dir) = path.to_str() else {
        return false;
    };
    let mut cmd = Command::new("git");
    scrub_ambient_git_overrides(&mut cmd);
    cmd.args(["-C", dir, "rev-parse", "--is-bare-repository"])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()
        .is_some_and(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true"
        })
}

fn accepted_base_project_config(repo_root: &Path) -> Option<crate::cli::DecapodProjectConfig> {
    let base_branch = resolve_base_branch(repo_root, None);
    let base_ref = base_ref_for_branch(repo_root, &base_branch)?;
    let dir = repo_root.to_str()?;
    let mut cmd = Command::new("git");
    scrub_ambient_git_overrides(&mut cmd);
    let output = cmd
        .args([
            "-C",
            dir,
            "show",
            &format!("{base_ref}:.decapod/config.toml"),
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    toml::from_str(&text).ok()
}

/// Resolve an explicitly opted-in bare local Git delivery remote under accepted
/// `repo.pr-readiness.v1` local proof. Never implicitly treats a non-bare local
/// worktree parent checkout as a delivery endpoint, and never permits
/// candidate-only config mutations to activate or redirect delivery (#2216).
fn resolve_explicit_local_git_delivery_remote(
    repo_root: &Path,
) -> Result<Option<PublishRemote>, DecapodError> {
    let Ok(candidate) = crate::cli::DecapodProjectConfig::load(repo_root) else {
        return Ok(None);
    };
    if candidate
        .proof
        .repository_contract
        .as_ref()
        .is_some_and(|c| c.canonical_local_target)
    {
        return Ok(None);
    }
    if !candidate.repo.allow_local_git_delivery_remote {
        if let Some(configured) = candidate.repo.delivery_remote_url.as_deref()
            && !is_network_remote_url(configured)
        {
            return Err(DecapodError::ValidationError(
                "LOCAL_DELIVERY_REMOTE_NOT_ACCEPTED: local/bare repo.delivery_remote_url requires explicit repo.allow_local_git_delivery_remote = true in accepted .decapod/config.toml"
                    .into(),
            ));
        }
        return Ok(None);
    }

    let local_profile_eligible = |config: &crate::cli::DecapodProjectConfig| {
        matches!(
            config.repo.effective_backend(),
            crate::cli::BackendType::Local | crate::cli::BackendType::Sqlite
        ) && !config.proof.uses_remote_preflight()
            && config
                .proof
                .required_profile
                .as_ref()
                .is_some_and(|p| p.id == crate::core::repository_profile::REQUIRED_PROFILE)
            && !config
                .proof
                .repository_contract
                .as_ref()
                .is_some_and(|c| c.canonical_local_target)
    };
    let accepted = accepted_base_project_config(repo_root).ok_or_else(|| {
        DecapodError::ValidationError(
            "LOCAL_DELIVERY_REMOTE_POLICY_UNACCEPTED: could not read accepted base .decapod/config.toml to verify allow_local_git_delivery_remote"
                .into(),
        )
    })?;
    if !local_profile_eligible(&candidate)
        || !local_profile_eligible(&accepted)
        || !accepted.repo.allow_local_git_delivery_remote
        || accepted.repo.delivery_remote_url != candidate.repo.delivery_remote_url
    {
        return Err(DecapodError::ValidationError(
            "LOCAL_DELIVERY_REMOTE_POLICY_UNACCEPTED: allow_local_git_delivery_remote and delivery_remote_url must match accepted base policy under repo.pr-readiness.v1 local proof; candidate-only activation or redirection is rejected"
                .into(),
        ));
    }

    let main_repo_canonical = get_main_repo_root(repo_root)
        .ok()
        .and_then(|p| p.canonicalize().ok());
    let validate_bare_target = |raw_url: &str| -> Result<PathBuf, DecapodError> {
        let raw_path = PathBuf::from(raw_url.trim().trim_start_matches("file://"));
        let canonical = raw_path.canonicalize().map_err(|_| {
            DecapodError::ValidationError(
                "LOCAL_DELIVERY_REMOTE_INVALID: configured bare Git delivery remote path does not exist"
                    .into(),
            )
        })?;
        if main_repo_canonical.as_ref() == Some(&canonical) || !is_bare_git_repository(&canonical) {
            return Err(DecapodError::ValidationError(
                "LOCAL_DELIVERY_REMOTE_INVALID: delivery remote must be a bare Git repository distinct from the local worktree parent"
                    .into(),
            ));
        }
        Ok(canonical)
    };

    let Some(configured_url) = accepted.repo.delivery_remote_url.as_deref() else {
        return Ok(None);
    };
    if is_network_remote_url(configured_url) {
        return Ok(None);
    }
    let canonical = validate_bare_target(configured_url)?;
    let name = git_remote_names(repo_root)?
        .into_iter()
        .find(|name| {
            git_remote_url(repo_root, name)
                .and_then(|url| {
                    PathBuf::from(url.trim().trim_start_matches("file://"))
                        .canonicalize()
                        .ok()
                })
                .as_ref()
                == Some(&canonical)
        })
        .unwrap_or_else(|| "origin".to_string());
    Ok(Some(PublishRemote {
        name,
        url: canonical.to_string_lossy().into_owned(),
    }))
}

/// Pure bounded `git ls-remote` readback for forge-independent Git remotes
/// (`DeliveryTier::GitPublished`). Only permits `file` protocol when
/// `allow_local_file` is explicitly true (accepted bare local delivery remote).
pub(crate) fn read_git_remote_ref_line(
    program: &Path,
    remote_url: &str,
    branch_ref: &str,
    allow_local_file: bool,
) -> Result<String, DecapodError> {
    if !crate::core::snapshot_provider::branch(branch_ref) {
        return Err(DecapodError::ValidationError(
            "GIT_REMOTE_REF_INVALID: invalid branch reference".into(),
        ));
    }
    let trimmed = remote_url.trim();
    let protocol_arg = if is_local_filesystem_remote_url(trimmed) {
        if !allow_local_file {
            return Err(DecapodError::ValidationError(
                "LOCAL_DELIVERY_REMOTE_NOT_ACCEPTED: file protocol transport is prohibited without accepted local bare Git delivery policy"
                    .into(),
            ));
        }
        "protocol.file.allow=always"
    } else if trimmed.starts_with("https://") {
        "protocol.https.allow=always"
    } else if trimmed.starts_with("http://") {
        "protocol.http.allow=always"
    } else if trimmed.starts_with("ssh://") || trimmed.starts_with("git@") {
        "protocol.ssh.allow=always"
    } else {
        return Err(DecapodError::ValidationError(
            "READINESS_REPOSITORY_UNSUPPORTED: unsupported Git remote transport protocol".into(),
        ));
    };
    let scratch = tempfile::tempdir().map_err(DecapodError::IoError)?;
    let mut command = Command::new(program);
    command
        .current_dir(scratch.path())
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", scratch.path())
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            protocol_arg,
            "-c",
            "http.followRedirects=false",
            "ls-remote",
            "--refs",
            "--exit-code",
            "--",
            trimmed,
            branch_ref,
        ]);
    for name in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "TMPDIR",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "SSH_AUTH_SOCK",
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_ASKPASS",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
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
    let capture = command.bounded_capture(
        crate::core::bounded_process::ProcessLimits {
            timeout: std::time::Duration::from_secs(30),
            max_output_bytes: 16 * 1024,
        },
        &crate::core::bounded_process::Cancellation::default(),
    )?;
    if capture.termination != crate::core::bounded_process::Termination::Exited
        || !capture.output.status.success()
    {
        return Err(DecapodError::ValidationError(
            "ACCEPTED_TARGET_UNAVAILABLE: remote Git accepted target read failed".into(),
        ));
    }
    let stdout = String::from_utf8(capture.output.stdout).map_err(|_| {
        DecapodError::ValidationError("GIT_REMOTE_INVALID: non-UTF8 Git output".into())
    })?;
    for line in stdout.lines() {
        if let Some((sha, reference)) = line.split_once('\t')
            && reference == branch_ref
            && matches!(sha.len(), 40 | 64)
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Ok(format!("{sha}\t{reference}"));
        }
    }
    Err(DecapodError::ValidationError(
        "ACCEPTED_TARGET_UNAVAILABLE: accepted branch was not found on remote".into(),
    ))
}

fn github_repo_slug(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = if let Some(path) = trimmed.strip_prefix("git@github.com:") {
        path
    } else if let Some(path) = trimmed.strip_prefix("https://github.com/") {
        path
    } else if let Some(path) = trimmed.strip_prefix("http://github.com/") {
        path
    } else {
        trimmed.strip_prefix("ssh://git@github.com/")?
    };

    let mut parts = path.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn git_remote_names(repo_root: &Path) -> Result<Vec<String>, DecapodError> {
    let dir = repo_root.to_str().unwrap_or(".");
    let mut cmd = Command::new("git");
    scrub_ambient_git_overrides(&mut cmd);
    let remotes = cmd
        .args(["-C", dir, "remote"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !remotes.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot inspect git remotes: {}",
            String::from_utf8_lossy(&remotes.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&remotes.stdout)
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect())
}

fn git_remote_url(repo_root: &Path, name: &str) -> Option<String> {
    let dir = repo_root.to_str().unwrap_or(".");
    let mut cmd = Command::new("git");
    scrub_ambient_git_overrides(&mut cmd);
    let mut remote = cmd
        .args(["-C", dir, "remote", "get-url", "--push", name])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !remote.status.success() {
        let mut fallback = Command::new("git");
        scrub_ambient_git_overrides(&mut fallback);
        remote = fallback
            .args(["-C", dir, "remote", "get-url", name])
            .bounded_output(CONTROL_TIMEOUT)
            .ok()?;
    }
    if !remote.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&remote.stdout).trim().to_string();
    (!url.is_empty()).then_some(url)
}

fn collect_network_remotes(repo_root: &Path) -> Result<Vec<PublishRemote>, DecapodError> {
    let mut candidates = Vec::new();
    for name in git_remote_names(repo_root)? {
        let Some(url) = git_remote_url(repo_root, &name) else {
            continue;
        };
        if is_network_remote_url(&url) {
            candidates.push(PublishRemote { name, url });
        }
    }
    Ok(candidates)
}

fn pick_network_remote(candidates: &[PublishRemote]) -> Option<PublishRemote> {
    candidates
        .iter()
        .find(|remote| remote.name == "origin")
        .cloned()
        .or_else(|| {
            candidates
                .iter()
                .find(|remote| remote.name == "upstream")
                .cloned()
        })
        .or_else(|| candidates.first().cloned())
}

fn local_remote_paths(repo_root: &Path) -> Result<Vec<PathBuf>, DecapodError> {
    let mut paths = Vec::new();
    for name in git_remote_names(repo_root)? {
        let Some(url) = git_remote_url(repo_root, &name) else {
            continue;
        };
        if is_network_remote_url(&url) {
            continue;
        }
        let path = PathBuf::from(url.trim_start_matches("file://"));
        if path.exists() {
            paths.push(path);
        }
    }
    Ok(paths)
}

fn ensure_git_remote(repo_root: &Path, name: &str, url: &str) -> Result<(), DecapodError> {
    let dir = repo_root.to_str().unwrap_or(".");
    if git_remote_url(repo_root, name).as_deref() == Some(url) {
        return Ok(());
    }
    if git_remote_url(repo_root, name).is_some() {
        return Ok(());
    }
    let output = Command::new("git")
        .args(["-C", dir, "remote", "add", name, url])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.contains("already exists") {
            return Err(DecapodError::ValidationError(format!(
                "Cannot add publish remote '{name}': {}",
                stderr.trim()
            )));
        }
    }
    Ok(())
}

/// Copy network remotes from a parent checkout onto a local-clone workspace
/// as `upstream` (origin stays the parent path).
pub(crate) fn inherit_network_remotes_from_parent(
    parent: &Path,
    workspace: &Path,
) -> Result<Option<PublishRemote>, DecapodError> {
    let Some(remote) = pick_network_remote(&collect_network_remotes(parent)?) else {
        return Ok(None);
    };
    let name = if git_remote_url(workspace, "origin").is_some() {
        "upstream"
    } else {
        "origin"
    };
    ensure_git_remote(workspace, name, &remote.url)?;
    Ok(Some(PublishRemote {
        name: name.to_string(),
        url: remote.url,
    }))
}

/// Resolve the same repository identity as publication without adding remotes,
/// fetching, pushing, or changing the original work branch. A local-clone
/// workspace may inspect its known parent remote but cannot silently rewrite it.
/// Readiness identity is deliberately separate from authenticated cloud/forge
/// identity. A local proof cannot be presented as a GitHub repository judgment.
pub(crate) struct ReadinessRepository {
    pub canonical_name: String,
    pub owner: String,
    pub repository: String,
    pub forge: Option<String>,
    pub delivery_tier: DeliveryTier,
    pub remote_url: String,
    pub local_target_root: Option<PathBuf>,
}

/// Pure, bounded local object/ref reads returning the raw process output.
/// No transport, URL rewrite, shell, credentials, hooks, ambient Git redirects
/// or replacement objects participate.
pub(crate) fn read_canonical_local_git_output(
    root: &Path,
    program: &Path,
    args: &[&str],
) -> Result<std::process::Output, DecapodError> {
    let output = Command::new(program)
        .current_dir(root)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .args(["--no-replace-objects", "-c", "protocol.allow=never"])
        .args(args)
        .bounded_capture(
            crate::core::bounded_process::ProcessLimits {
                timeout: std::time::Duration::from_secs(30),
                max_output_bytes: 1024 * 1024,
            },
            &crate::core::bounded_process::Cancellation::default(),
        )?;
    if output.termination != crate::core::bounded_process::Termination::Exited {
        return Err(DecapodError::ValidationError(
            "LOCAL_TARGET_UNAVAILABLE: canonical local Git read did not finish".into(),
        ));
    }
    Ok(output.output)
}

/// Pure, bounded local object/ref reads. No transport, URL rewrite, shell,
/// credentials, hooks, ambient Git redirects or replacement objects participate.
pub(crate) fn read_canonical_local_git(
    root: &Path,
    program: &Path,
    args: &[&str],
) -> Result<String, DecapodError> {
    let output = read_canonical_local_git_output(root, program, args)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(
            "LOCAL_TARGET_UNAVAILABLE: canonical local Git read failed".into(),
        ));
    }
    String::from_utf8(output.stdout)
        .map(|text| text.trim().to_owned())
        .map_err(|_| {
            DecapodError::ValidationError("LOCAL_TARGET_INVALID: non-UTF8 Git output".into())
        })
}

fn is_valid_git_commit_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Result of resolving the authoritative accepted-target commit OID for a
/// `canonical_local_target = true` repository strictly read-only (#2682).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CanonicalLocalTargetResolution {
    pub oid: String,
    pub authoritative_ref: String,
    pub local_oid: String,
    pub remote_tracking_oid: Option<String>,
    pub local_strictly_behind_origin: bool,
}

/// Resolve the accepted target OID for a `canonical_local_target = true`
/// repository without ever mutating the root checkout or `refs/heads/<branch>`
/// (`INV-ROOT-ISOLATION`, #2682):
/// - If `refs/remotes/origin/<branch>` does not exist or equals `refs/heads/<branch>`,
///   returns `refs/heads/<branch>`.
/// - If `refs/heads/<branch>` is a strict ancestor of fetched `refs/remotes/origin/<branch>`,
///   resolves read-only to `refs/remotes/origin/<branch>` so pre-merge readiness
///   and post-merge `todo done --validated --commit` do not deadlock against an
///   isolated root checkout.
/// - If `refs/heads/<branch>` is ahead of or diverged from `refs/remotes/origin/<branch>`,
///   fails closed with explicit `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT` diagnosis.
pub(crate) fn resolve_canonical_local_target_oid(
    root: &Path,
    program: &Path,
    branch: &str,
) -> Result<CanonicalLocalTargetResolution, DecapodError> {
    let local_ref = format!("refs/heads/{branch}");
    if !crate::core::snapshot_provider::branch(&local_ref) {
        return Err(DecapodError::ValidationError(
            "LOCAL_TARGET_INVALID: invalid accepted target branch".into(),
        ));
    }
    let local_oid = read_canonical_local_git(
        root,
        program,
        &["rev-parse", "--verify", &format!("{local_ref}^{{commit}}")],
    )?;
    if !is_valid_git_commit_oid(&local_oid) {
        return Err(DecapodError::ValidationError(
            "LOCAL_TARGET_INVALID: expected exact commit identity".into(),
        ));
    }

    let remote_ref = format!("refs/remotes/origin/{branch}");
    let remote_rev = read_canonical_local_git_output(
        root,
        program,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{remote_ref}^{{commit}}"),
        ],
    )?;
    let remote_oid = if remote_rev.status.success() {
        let oid = String::from_utf8(remote_rev.stdout)
            .map(|text| text.trim().to_owned())
            .map_err(|_| {
                DecapodError::ValidationError("LOCAL_TARGET_INVALID: non-UTF8 Git output".into())
            })?;
        if !is_valid_git_commit_oid(&oid) {
            return Err(DecapodError::ValidationError(
                "LOCAL_TARGET_INVALID: expected exact remote-tracking commit identity".into(),
            ));
        }
        Some(oid)
    } else {
        // Distinguish absent tracking ref (pure local repo) from a corrupt tracking ref.
        let exists = read_canonical_local_git_output(
            root,
            program,
            &["show-ref", "--verify", "--quiet", &remote_ref],
        )?;
        if exists.status.code() == Some(1) {
            None
        } else {
            return Err(DecapodError::ValidationError(format!(
                "LOCAL_TARGET_INVALID: fetched tracking ref {remote_ref} could not be resolved as a commit"
            )));
        }
    };

    let Some(origin_oid) = remote_oid else {
        return Ok(CanonicalLocalTargetResolution {
            oid: local_oid.clone(),
            authoritative_ref: local_ref,
            local_oid,
            remote_tracking_oid: None,
            local_strictly_behind_origin: false,
        });
    };

    if origin_oid == local_oid {
        return Ok(CanonicalLocalTargetResolution {
            oid: local_oid.clone(),
            authoritative_ref: local_ref,
            local_oid,
            remote_tracking_oid: Some(origin_oid),
            local_strictly_behind_origin: false,
        });
    }

    let local_behind = read_canonical_local_git_output(
        root,
        program,
        &["merge-base", "--is-ancestor", &local_oid, &origin_oid],
    )?;
    match local_behind.status.code() {
        Some(0) => Ok(CanonicalLocalTargetResolution {
            oid: origin_oid.clone(),
            authoritative_ref: remote_ref,
            local_oid,
            remote_tracking_oid: Some(origin_oid),
            local_strictly_behind_origin: true,
        }),
        Some(1) => {
            let local_ahead = read_canonical_local_git_output(
                root,
                program,
                &["merge-base", "--is-ancestor", &origin_oid, &local_oid],
            )?;
            let drift_kind = match local_ahead.status.code() {
                Some(0) => "local_ahead_of_origin",
                Some(1) => "diverged",
                _ => {
                    return Err(DecapodError::ValidationError(
                        "LOCAL_TARGET_UNAVAILABLE: unable to verify canonical local target ancestry"
                            .into(),
                    ));
                }
            };
            Err(DecapodError::ValidationError(format!(
                "STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT ({drift_kind}): canonical local target {local_ref} ({local_oid}) differs from fetched {remote_ref} ({origin_oid}) and is not strictly behind origin; reconcile the local target branch outside agent worktrees or synchronize before validation/completion"
            )))
        }
        _ => Err(DecapodError::ValidationError(
            "LOCAL_TARGET_UNAVAILABLE: unable to verify canonical local target ancestry".into(),
        )),
    }
}

fn canonical_local_readiness_repository(
    repo_root: &Path,
    candidate: &crate::cli::DecapodProjectConfig,
) -> Result<ReadinessRepository, DecapodError> {
    let denied = || {
        DecapodError::ValidationError(
        "LOCAL_TARGET_POLICY_UNACCEPTED: canonical local Git authority requires an already accepted repository-local contract, local backend, and unchanged target branch; no cloud or forge fallback is permitted".into(),
    )
    };
    let root = get_main_repo_root(repo_root)?.canonicalize()?;
    let git_dir = root.join(".git");
    let metadata = std::fs::symlink_metadata(&git_dir)?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(denied());
    }
    let canonical = crate::cli::DecapodProjectConfig::load(&root)?;
    let local_profile = |config: &crate::cli::DecapodProjectConfig| {
        matches!(
            config.repo.backend,
            Some(crate::cli::BackendType::Local | crate::cli::BackendType::Sqlite)
        ) && !config.proof.uses_remote_preflight()
            && config
                .proof
                .required_profile
                .as_ref()
                .is_some_and(|profile| {
                    profile.id == crate::core::repository_profile::REQUIRED_PROFILE
                })
            && config
                .proof
                .repository_contract
                .as_ref()
                .is_some_and(|contract| contract.canonical_local_target)
    };
    let branch = resolve_base_branch(&root, None);
    let reference = format!("refs/heads/{branch}");
    if !local_profile(candidate)
        || !local_profile(&canonical)
        || resolve_base_branch(repo_root, None) != branch
        || !crate::core::snapshot_provider::branch(&reference)
    {
        return Err(denied());
    }
    let git = crate::readiness_installed_tool(repo_root, "git")?;
    let resolved_target = resolve_canonical_local_target_oid(&root, &git, &branch)?;
    let accepted_sha = resolved_target.oid;
    let bytes = read_canonical_local_git(
        &root,
        &git,
        &["show", &format!("{accepted_sha}:.decapod/config.toml")],
    )?;
    let accepted: crate::cli::DecapodProjectConfig =
        toml::from_str(&bytes).map_err(|_| denied())?;
    if !local_profile(&accepted)
        || resolve_base_branch_from_config(&accepted) != Some(branch.as_str())
    {
        return Err(denied());
    }
    let candidate_sha =
        read_canonical_local_git(repo_root, &git, &["rev-parse", "--verify", "HEAD^{commit}"])
            .map_err(|_| denied())?;
    crate::core::repository_profile::verify_accepted_transition(
        repo_root,
        &accepted_sha,
        &candidate_sha,
        accepted.proof.required_profile.as_ref(),
        candidate.proof.required_profile.as_ref(),
        &accepted.proof.commands,
        &candidate.proof.commands,
        accepted.proof.repository_contract.as_ref(),
        candidate.proof.repository_contract.as_ref(),
        crate::core::repository_profile::transition_approval::ApprovalInput::from_environment(
            crate::ValidationScope::public_validate() == crate::ValidationScope::CiLocal,
        ),
    )
    .map_err(|_| denied())?;
    let accepted_carrier = accepted.proof.carrier.as_ref();
    if candidate.proof.carrier.as_ref() != accepted_carrier {
        return Err(DecapodError::ValidationError(
            "CARRIER_POLICY_NOT_ACCEPTED: candidate cannot introduce, remove, or modify [proof.carrier] under canonical local target".into(),
        ));
    }
    let forge = if let Some(carrier) = accepted_carrier {
        carrier
            .validate()
            .and_then(|()| {
                carrier
                    .forge
                    .validate_remote_compatibility(&root.to_string_lossy(), true)
            })
            .map_err(DecapodError::ValidationError)?;
        Some(carrier.forge.as_str().to_string())
    } else {
        None
    };
    // A location-bound local identity is intentionally nonportable. Moving the
    // canonical repository or replacing its target requires fresh validation.
    let identity = crate::core::readiness_evidence::digest(&(
        "canonical_local_git.v1",
        &root,
        git_dir.canonicalize()?,
    ))
    .map_err(|_| denied())?;
    Ok(ReadinessRepository {
        canonical_name: format!("local-git:{identity}"),
        owner: String::new(),
        repository: String::new(),
        forge,
        delivery_tier: DeliveryTier::LocalVerified,
        remote_url: root.to_string_lossy().into_owned(),
        local_target_root: Some(root),
    })
}

fn resolve_base_branch_from_config(config: &crate::cli::DecapodProjectConfig) -> Option<&str> {
    config.repo.base_branch.as_deref()
}

pub(crate) fn resolve_readiness_repository(
    repo_root: &Path,
) -> Result<ReadinessRepository, DecapodError> {
    let loaded_config = crate::cli::DecapodProjectConfig::load(repo_root).ok();
    if let Some(config) = &loaded_config {
        let requests_local = |config: &crate::cli::DecapodProjectConfig| {
            config
                .proof
                .repository_contract
                .as_ref()
                .is_some_and(|contract| contract.canonical_local_target)
        };
        let canonical_requests_local = get_main_repo_root(repo_root)
            .ok()
            .and_then(|root| crate::cli::DecapodProjectConfig::load(&root).ok())
            .is_some_and(|canonical| requests_local(&canonical));
        if requests_local(config) || canonical_requests_local {
            // Removing the candidate flag cannot switch an accepted local
            // authority to a candidate-selected network remote.
            return canonical_local_readiness_repository(repo_root, config);
        }
    }
    let repo_local_profile_eligible = loaded_config.as_ref().is_some_and(|config| {
        matches!(
            config.repo.effective_backend(),
            crate::cli::BackendType::Local | crate::cli::BackendType::Sqlite
        ) && !config.proof.uses_remote_preflight()
            && config
                .proof
                .required_profile
                .as_ref()
                .is_some_and(|p| p.id == crate::core::repository_profile::REQUIRED_PROFILE)
    });
    let mut candidates = collect_network_remotes(repo_root)?;
    if candidates.is_empty() {
        let mut parents = local_remote_paths(repo_root)?;
        if let Some(host) = host_repo_from_canonical_workspace(repo_root) {
            parents.push(host);
        }
        for parent in parents {
            if parent != repo_root {
                candidates.extend(collect_network_remotes(&parent)?);
            }
        }
    }
    let resolved_carrier = if let Some(candidate) = &loaded_config {
        let accepted = accepted_base_project_config(repo_root);
        let accepted_carrier = accepted.as_ref().and_then(|c| c.proof.carrier.as_ref());
        let candidate_carrier = candidate.proof.carrier.as_ref();
        if candidate_carrier.is_some() || accepted_carrier.is_some() {
            if accepted.is_none() || candidate_carrier != accepted_carrier {
                return Err(DecapodError::ValidationError(
                    "CARRIER_POLICY_NOT_ACCEPTED: [proof.carrier] must match accepted base policy; candidate cannot introduce, remove, or modify forge/carrier declarations".into(),
                ));
            }
            if let Some(carrier) = candidate_carrier {
                carrier.validate().map_err(DecapodError::ValidationError)?;
            }
        }
        candidate_carrier.cloned()
    } else {
        None
    };
    let remote = match pick_network_remote(&candidates) {
        Some(remote) => remote,
        None => {
            if let Some(local_bare) = resolve_explicit_local_git_delivery_remote(repo_root)? {
                let declared_forge = if let Some(carrier) = &resolved_carrier {
                    carrier
                        .forge
                        .validate_remote_compatibility(&local_bare.url, false)
                        .map_err(DecapodError::ValidationError)?;
                    Some(carrier.forge.as_str().to_string())
                } else {
                    None
                };
                let raw_digest = crate::core::readiness_evidence::digest(&(
                    "git_remote_local_bare.v1",
                    &local_bare.url,
                ))
                .map_err(|_| {
                    DecapodError::ValidationError(
                        "READINESS_REPOSITORY_INVALID: failed to hash bare Git delivery remote"
                            .into(),
                    )
                })?;
                let hex = raw_digest.strip_prefix("sha256:").unwrap_or(&raw_digest);
                return Ok(ReadinessRepository {
                    canonical_name: format!("git-remote:{hex}"),
                    owner: String::new(),
                    repository: String::new(),
                    forge: declared_forge,
                    delivery_tier: DeliveryTier::GitPublished,
                    remote_url: local_bare.url,
                    local_target_root: None,
                });
            }
            return Err(DecapodError::ValidationError(
                "READINESS_REPOSITORY_MISSING: configure the accepted upstream repository before validation"
                    .into(),
            ));
        }
    };
    if let Some(canonical) = crate::core::repo_identity::parse_github_repository(&remote.url) {
        if let Some(carrier) = &resolved_carrier {
            carrier
                .forge
                .validate_remote_compatibility(&remote.url, false)
                .map_err(DecapodError::ValidationError)?;
        }
        let identity = crate::core::repo_identity::resolve_repository_identity_from_remote(
            &format!("https://github.com/{canonical}.git"),
        )?;
        return Ok(ReadinessRepository {
            canonical_name: identity.canonical_name,
            owner: identity.owner,
            repository: identity.repository,
            forge: Some("github".to_string()),
            delivery_tier: DeliveryTier::ForgeAdmitted,
            remote_url: identity.remote_url,
            local_target_root: None,
        });
    }
    // Non-GitHub Git remotes are supported under `repo.pr-readiness.v1` local
    // proof as Tier 2 (`git_published`); `decapod.pr-readiness.v1` and remote
    // CI preflights remain strictly bound to reviewed forge adapters (#2216/#2272).
    if repo_local_profile_eligible {
        let declared_forge = if let Some(carrier) = &resolved_carrier {
            carrier
                .forge
                .validate_remote_compatibility(&remote.url, false)
                .map_err(DecapodError::ValidationError)?;
            Some(carrier.forge.as_str().to_string())
        } else {
            None
        };
        if let Some(candidate) = &loaded_config
            && let Some(configured_url) = candidate.repo.delivery_remote_url.as_deref()
        {
            let accepted = accepted_base_project_config(repo_root);
            if accepted
                .as_ref()
                .and_then(|c| c.repo.delivery_remote_url.as_deref())
                != Some(configured_url)
            {
                return Err(DecapodError::ValidationError(
                    "LOCAL_DELIVERY_REMOTE_POLICY_UNACCEPTED: repo.delivery_remote_url must match accepted base policy"
                        .into(),
                ));
            }
        }
        let redacted = publication::redact_remote(&remote.url);
        let raw_digest = crate::core::readiness_evidence::digest(&("git_remote.v1", &redacted))
            .map_err(|_| {
                DecapodError::ValidationError(
                    "READINESS_REPOSITORY_INVALID: failed to hash forge-independent Git remote"
                        .into(),
                )
            })?;
        let hex = raw_digest.strip_prefix("sha256:").unwrap_or(&raw_digest);
        return Ok(ReadinessRepository {
            canonical_name: format!("git-remote:{hex}"),
            owner: String::new(),
            repository: String::new(),
            forge: declared_forge,
            delivery_tier: DeliveryTier::GitPublished,
            remote_url: remote.url,
            local_target_root: None,
        });
    }
    Err(DecapodError::ValidationError(
        "READINESS_REPOSITORY_UNSUPPORTED: no reviewed provider adapter for this remote".into(),
    ))
}

fn resolve_publish_remote(repo_root: &Path) -> Result<PublishRemote, DecapodError> {
    if let Some(remote) = pick_network_remote(&collect_network_remotes(repo_root)?) {
        return Ok(remote);
    }

    // Local-clone workspaces inherit `origin` as a filesystem path. Walk that
    // parent (and the canonical host checkout) for a network remote, then add
    // it as `upstream` so `workspace publish` can push (GitHub #1259 / #758).
    let mut parents = local_remote_paths(repo_root)?;
    if let Some(host) = host_repo_from_canonical_workspace(repo_root) {
        parents.push(host);
    }
    for parent in parents {
        if parent == repo_root {
            continue;
        }
        if let Some(remote) = inherit_network_remotes_from_parent(&parent, repo_root)? {
            return Ok(remote);
        }
    }

    // Explicitly accepted bare local Git delivery remote under `repo.pr-readiness.v1` (#2216).
    if let Some(bare_remote) = resolve_explicit_local_git_delivery_remote(repo_root)? {
        return Ok(bare_remote);
    }

    Err(DecapodError::ValidationError(
        "Cannot publish: no network-capable git remote is configured. The workspace may inherit a local-clone origin; Decapod tried to copy a GitHub remote from the parent checkout and did not find one. Add the upstream Git remote (or explicitly opt into a bare local delivery remote in accepted .decapod/config.toml) before retrying. No commit was pushed.".to_string(),
    ))
}

fn publish_push_failure(stderr: &str, branch: &str, remote: &str) -> String {
    // Transport diagnostics may contain credential-bearing URLs or headers.
    let detail = "Git did not confirm a successful push (raw transport output withheld)";
    let divergence = stderr.contains("non-fast-forward") || stderr.contains("fetch first");

    if divergence {
        format!(
            "Workspace publication requires a fast-forward push and Decapod never force-pushes. Git rejected {remote}/{branch} because the remote branch has diverged: {detail}\nRemediation: Do not run `git push --force` or `git push --force-with-lease`. Fetch the remote, inspect the divergence, reconcile it with a reviewed merge or rebase in this workspace, rerun `decapod validate`, and retry `decapod workspace publish`. Stop for human judgment if history would need to be rewritten."
        )
    } else {
        format!(
            "PUBLICATION_OUTCOME_UNKNOWN: {remote}/{branch}: {detail}. The server may have accepted the commit before acknowledgement was lost. Preserve the branch and inspect the exact push destination with `git ls-remote` before retrying `decapod workspace publish`; an idempotent retry verifies the remote commit and reuses a matching PR. Never delete the branch or force-push to recover. If history differs, fetch, reconcile, and rerun `decapod validate`."
        )
    }
}

/// Publish workspace changes: commit, push, and optionally create a PR
pub fn publish_workspace(
    repo_root: &Path,
    title: Option<String>,
    description: Option<String>,
) -> Result<PublishResult, DecapodError> {
    publish_workspace_with_readiness(
        repo_root,
        title,
        description,
        &crate::ReadinessInvocation::default(),
    )
}

/// Warnings emitted when a workspace PR is created and admitted.
pub fn pr_admission_warnings(repo_root: &Path) -> Vec<String> {
    vec![
        "PR admission applies to the observed head and base only. It does not authorize merge; subsequent head, base or required-context changes require fresh applicable proof and merge checks.".into(),
        crate::core::validate::todo_tmp_cleanup_instruction(repo_root),
    ]
}

/// Compute the exact structured publication plan without mutating git, remote, or PRs (#1064).
pub fn plan_workspace_publish(
    repo_root: &Path,
    options: &PublishOptions,
) -> Result<PublishDryRunPlan, DecapodError> {
    let status = get_workspace_status(repo_root)?;
    let mut blockers = Vec::new();
    let mut warnings = Vec::new();
    let dir = repo_root.to_str().unwrap_or(".");

    if !status.git.in_worktree {
        blockers.push(serde_json::json!({
            "code": "WORKTREE_REQUIRED",
            "message": "Cannot publish: not in a git worktree. Run `decapod workspace ensure` first."
        }));
    }
    if status.git.is_protected {
        blockers.push(serde_json::json!({
            "code": "PROTECTED_BRANCH_BLOCKED",
            "message": format!("Cannot publish from protected branch '{}'.", status.git.current_branch)
        }));
    }
    if let Some(expected_branch) = options.target_branch.as_deref()
        && expected_branch != status.git.current_branch
    {
        blockers.push(serde_json::json!({
            "code": "TARGET_BRANCH_MISMATCH",
            "message": format!(
                "Requested --branch '{}' does not match active workspace branch '{}'; Decapod publishes the same branch without rewriting history.",
                expected_branch, status.git.current_branch
            )
        }));
    }

    let base_branch = resolve_base_branch(repo_root, None);
    let local_head = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-C", dir, "rev-parse", "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let base_ref =
        base_ref_for_branch(repo_root, &base_branch).unwrap_or_else(|| base_branch.clone());
    let mut changed_set =
        publication::branch_changed_paths(repo_root, &base_ref, "HEAD").unwrap_or_default();
    if status.git.has_local_mods {
        let porcelain = Command::new("git")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(["-C", dir, "status", "--porcelain", "-z"])
            .bounded_output(CONTROL_TIMEOUT)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        for entry in porcelain.split('\0').filter(|e| e.len() > 3) {
            changed_set.insert(entry[3..].to_string());
        }
        warnings.push("Workspace has uncommitted local changes; commit and validate before actual publication.".to_string());
    }
    let changed_paths: Vec<String> = changed_set.into_iter().collect();
    let disallowed_paths: Vec<String> = changed_paths
        .iter()
        .filter(|p| !publication::is_governance_only_path(p))
        .cloned()
        .collect();
    let governance_only_valid = disallowed_paths.is_empty();
    if options.mode == crate::cli::WorkspacePublishMode::GovernanceOnly && !governance_only_valid {
        blockers.push(serde_json::json!({
            "code": "GOVERNANCE_ONLY_MODE_VIOLATION",
            "message": format!(
                "--mode governance-only refuses {} non-governance path(s); use --mode full or separate implementation changes.",
                disallowed_paths.len()
            ),
            "disallowed_paths": disallowed_paths,
        }));
    }

    let remote_resolved = resolve_publish_remote(repo_root);
    let (remote_url_raw, remote_url_redacted) = match &remote_resolved {
        Ok(r) => (Some(r.url.clone()), publication::redact_remote(&r.url)),
        Err(_) => {
            // Fallback to origin URL for read-only local/bare-remote dry-run planning.
            let origin = Command::new("git")
                .env("GIT_OPTIONAL_LOCKS", "0")
                .args(["-C", dir, "remote", "get-url", "origin"])
                .bounded_output(CONTROL_TIMEOUT)
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|u| !u.is_empty());
            match origin {
                Some(url) => {
                    let redacted = publication::redact_remote(&url);
                    warnings.push(
                        "Remote is non-GitHub or local; forge PR verification is unavailable for this remote."
                            .to_string(),
                    );
                    (Some(url), redacted)
                }
                None => {
                    blockers.push(serde_json::json!({
                        "code": "PUBLISH_REMOTE_UNAVAILABLE",
                        "message": "No publish remote could be resolved."
                    }));
                    (None, String::new())
                }
            }
        }
    };

    let (remote_head, divergence) = match remote_url_raw.as_deref() {
        Some(url) if !local_head.is_empty() => {
            match publication::classify_remote_divergence(
                repo_root,
                url,
                &status.git.current_branch,
                &local_head,
            ) {
                Ok((sha, div)) => (sha, div.to_string()),
                Err(_) => {
                    warnings.push(
                        "Could not reach remote to check divergence (offline or unauthenticated)."
                            .to_string(),
                    );
                    (None, "remote_unverified".to_string())
                }
            }
        }
        _ => (None, "remote_unverified".to_string()),
    };

    if divergence == "diverged_decision_gate" {
        blockers.push(serde_json::json!({
            "code": "REMOTE_BRANCH_DIVERGED",
            "decision_gate": true,
            "message": format!(
                "Remote branch '{}' has diverged from local HEAD ({}). Decapod never force-pushes silently; fetch, inspect divergence, reconcile in this workspace, rerun `decapod validate`, and retry.",
                status.git.current_branch, local_head
            )
        }));
    }

    let slug = github_repo_slug(&remote_url_redacted);
    let target_pr = match (slug.as_deref(), options.target_pr) {
        (Some(slug), Some(pr_num)) => {
            match publication::diagnostic_read_pr(repo_root, slug, pr_num) {
                Ok(pr_info) => {
                    if pr_info["state"] != "open"
                        || pr_info["head_branch"].as_str()
                            != Some(status.git.current_branch.as_str())
                        || pr_info["base_branch"].as_str() != Some(base_branch.as_str())
                    {
                        blockers.push(serde_json::json!({
                            "code": "PR_TARGET_MISMATCH",
                            "message": format!(
                                "Target PR #{pr_num} does not match open branch '{}' -> '{}'.",
                                status.git.current_branch, base_branch
                            )
                        }));
                    }
                    Some(pr_info)
                }
                Err(_) => {
                    blockers.push(serde_json::json!({
                        "code": "PR_TARGET_UNVERIFIED",
                        "message": format!("Unable to verify requested target PR #{pr_num} on '{slug}'.")
                    }));
                    None
                }
            }
        }
        (Some(slug), None) => {
            match publication::find_open_pr_for_branch(repo_root, slug, &status.git.current_branch)
            {
                Ok(Some(pr_num)) => publication::diagnostic_read_pr(repo_root, slug, pr_num).ok(),
                _ => None,
            }
        }
        (None, Some(pr_num)) => {
            blockers.push(serde_json::json!({
                "code": "PR_TARGET_UNVERIFIED",
                "message": format!("Requested --pr #{pr_num} requires a GitHub remote.")
            }));
            None
        }
        (None, None) => None,
    };

    let action = if !blockers.is_empty() {
        "blocked"
    } else if target_pr.is_some() {
        "reuse_existing_pr"
    } else {
        "create_new_pr"
    }
    .to_string();

    Ok(PublishDryRunPlan {
        schema_version: "decapod.workspace-publish-plan.v1".to_string(),
        dry_run: true,
        mode: options.mode,
        branch: status.git.current_branch,
        base_branch,
        remote_url: remote_url_redacted,
        local_head,
        remote_head,
        divergence,
        target_pr,
        action,
        changed_paths,
        governance_only_valid,
        disallowed_paths,
        blockers,
        warnings,
    })
}

pub(crate) fn publish_workspace_with_readiness(
    repo_root: &Path,
    title: Option<String>,
    description: Option<String>,
    readiness_invocation: &crate::ReadinessInvocation,
) -> Result<PublishResult, DecapodError> {
    publish_workspace_with_options(
        repo_root,
        PublishOptions {
            title,
            description,
            target_pr: None,
            target_branch: None,
            mode: crate::cli::WorkspacePublishMode::Full,
            dry_run: false,
        },
        readiness_invocation,
    )
}

pub(crate) fn publish_workspace_with_options(
    repo_root: &Path,
    options: PublishOptions,
    readiness_invocation: &crate::ReadinessInvocation,
) -> Result<PublishResult, DecapodError> {
    let title = options.title;
    let description = options.description;
    let target_pr = options.target_pr;
    let target_branch = options.target_branch;
    let mode = options.mode;
    crate::core::validation_runtime::require_full_readiness_environment()?;
    readiness_invocation.validate()?;
    let actor = readiness_invocation.resolved_agent_id();
    let status = get_workspace_status_for_actor(repo_root, &actor)?;

    // 1. Must be in a worktree on an unprotected branch
    if !status.git.in_worktree {
        return Err(DecapodError::ValidationError(
            "Cannot publish: not in a git worktree. Run `decapod workspace ensure` first."
                .to_string(),
        ));
    }
    if status.git.is_protected {
        return Err(DecapodError::ValidationError(format!(
            "Cannot publish: on protected branch '{}'. Work must be on a feature branch.",
            status.git.current_branch
        )));
    }
    if let Some(expected_branch) = target_branch.as_deref()
        && expected_branch != status.git.current_branch
    {
        return Err(DecapodError::ValidationError(format!(
            "TARGET_BRANCH_MISMATCH: requested --branch '{}' does not match active workspace branch '{}'",
            expected_branch, status.git.current_branch
        )));
    }
    let skip_validation = crate::resolve_accepted_skip_validation(repo_root)?;
    if !skip_validation {
        verify_trajectory_binding_for_readiness(repo_root, &status.git.current_branch)?;
        verify_current_governance_for_publish(repo_root)?;
    }
    verify_eval_gate_for_workspace(repo_root)?;

    if crate::cli::DecapodProjectConfig::load(repo_root)?
        .proof
        .repository_contract
        .as_ref()
        .is_some_and(|contract| contract.canonical_local_target)
    {
        return Err(DecapodError::ValidationError(
            "LOCAL_TARGET_PUBLICATION_UNSUPPORTED: canonical local Git proof cannot authorize forge publication; establish target equivalence and independent publication authority".into(),
        ));
    }

    // Resolve the actual network remote before committing. Decapod-created
    // worktrees can inherit a local-clone origin, which must never be
    // treated as publication to the upstream GitHub repository.
    let publish_remote = resolve_publish_remote(repo_root)?;
    let base_branch = resolve_base_branch(repo_root, None);
    let main_repo = get_main_repo_root(repo_root)?;
    let base_integration_resource = format!("resource:integration:{base_branch}");
    if crate::core::cloud_workspace::is_cloud_project(repo_root)
        || crate::core::cloud_workspace::is_cloud_project(&main_repo)
    {
        crate::core::cloud_workspace::enforce_cloud_shared_resources(
            repo_root,
            &["resource:integration", &base_integration_resource],
            "workspace.publish",
        )?;
    } else {
        todo::enforce_shared_resource_available(
            &main_repo.join(".decapod/data"),
            &actor,
            &["resource:integration", &base_integration_resource],
            "workspace.publish",
        )?;
    }
    if let Ok(changed_files) = crate::plan_governance::collect_candidate_changed_files(repo_root) {
        crate::core::effective_grant::enforce_workspace_publish_grant(
            repo_root,
            &main_repo.join(".decapod/data"),
            &actor,
            &changed_files,
        )?;
    }
    let publish_task_id = crate::plan_governance::load_plan(repo_root)
        .ok()
        .flatten()
        .and_then(|p| p.todo_ids.first().cloned());
    let sec_report = crate::core::action_admission::verify_security_readiness_for_candidate(
        repo_root,
        &main_repo.join(".decapod/data"),
        publish_task_id.as_deref(),
    )?;
    if !sec_report.ready {
        let details = sec_report
            .blockers
            .iter()
            .map(|b| format!("{}: {} [{}]", b.code, b.detail, b.recovery))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(DecapodError::ValidationError(format!(
            "SECURITY_ADMISSION_BLOCKED: {details}"
        )));
    }

    let dir = repo_root.to_str().unwrap_or(".");

    // 2. Stage and commit any uncommitted changes
    if status.git.has_local_mods {
        let add_output = Command::new("git")
            .args(["-C", dir, "add", "-A"])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if !add_output.status.success() {
            return Err(DecapodError::ValidationError(
                "Failed to stage publication changes. Inspect local Git state and retry; raw diagnostics are withheld to protect credentials.".into(),
            ));
        }

        // Refuse before creating history: a later checkpoint cannot repair an
        // already-authored commit that never recorded its own proof.
        if !skip_validation {
            crate::core::governance_document::verify_staged_checkpoint(repo_root)?;
        }

        let commit_msg = title
            .as_deref()
            .unwrap_or("decapod: publish workspace changes");
        let commit_output = Command::new("git")
            .args(["-C", dir, "commit", "-m", commit_msg])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if !commit_output.status.success() {
            let stderr = String::from_utf8_lossy(&commit_output.stderr);
            // Allow "nothing to commit" as non-fatal
            if !stderr.contains("nothing to commit") {
                return Err(DecapodError::ValidationError(
                    "Failed to commit publication changes. Inspect local hooks and Git state, revalidate, and retry; raw diagnostics are withheld to protect credentials.".into(),
                ));
            }
        }
    }

    if !skip_validation {
        ensure_validation_artifacts_staged(repo_root)?;
        ensure_required_governance_artifacts_in_pr(repo_root, &base_branch)?;
        ensure_material_specs_change_in_pr(repo_root, &base_branch)?;
        ensure_managed_spec_projections_in_pr(repo_root, &base_branch)?;
        publication::verify_spec_reviews(repo_root, &base_branch)?;
    }

    // Get current commit hash
    let hash_output = Command::new("git")
        .args(["-C", dir, "rev-parse", "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !hash_output.status.success() {
        return Err(DecapodError::ValidationError(
            "Cannot publish: cannot resolve HEAD.".into(),
        ));
    }
    let commit_hash = String::from_utf8_lossy(&hash_output.stdout)
        .trim()
        .to_string();

    if !skip_validation {
        publication::verify_committed_bundle(repo_root, &commit_hash)?;
    }
    if mode == crate::cli::WorkspacePublishMode::GovernanceOnly {
        let base_ref =
            base_ref_for_branch(repo_root, &base_branch).unwrap_or_else(|| base_branch.clone());
        let branch_paths = publication::branch_changed_paths(repo_root, &base_ref, &commit_hash)?;
        let disallowed: Vec<String> = branch_paths
            .into_iter()
            .filter(|p| !publication::is_governance_only_path(p))
            .collect();
        if !disallowed.is_empty() {
            return Err(DecapodError::ValidationError(format!(
                "GOVERNANCE_ONLY_MODE_VIOLATION: --mode governance-only refuses non-governance changes ({}); use --mode full or isolate governance commits.",
                disallowed.join(", ")
            )));
        }
    }
    if !skip_validation {
        verify_current_governance_for_publish(repo_root)?;
    }
    // Preflight against the same base that publication will use. This runs
    // before any push or PR creation and never mutates the worktree.
    check_merge_conflicts(repo_root, &base_branch)?;

    // Decision gate on remote branch divergence before any push attempt.
    if let Ok((Some(remote_sha), "diverged_decision_gate")) =
        publication::classify_remote_divergence(
            repo_root,
            &publish_remote.url,
            &status.git.current_branch,
            &commit_hash,
        )
    {
        return Err(DecapodError::ValidationError(format!(
            "REMOTE_BRANCH_DIVERGED: remote {}/{} is at {remote_sha} which is not an ancestor of local HEAD {commit_hash}. Decapod never force-pushes silently; fetch, reconcile divergence in this workspace, rerun `decapod validate`, and retry.",
            publish_remote.name, status.git.current_branch
        )));
    }

    // Auto-commit above changes HEAD. Evaluate the current committed work
    // branch now, immediately before its first publication, through the same
    // full binary readiness contract as CLI/RPC validate — unless the accepted
    // repository `.decapod/config.toml` explicitly opted into `skip_validation = true`.
    let readiness = if skip_validation {
        None
    } else {
        let verified =
            crate::enforce_workbranch_readiness_before_push(repo_root, readiness_invocation)?;
        publication::verify_committed_bundle(repo_root, &commit_hash)?;
        Some(verified)
    };

    // 3. Push branch to the selected network remote. Local validation already
    // passed on this exact commit before publish, so disable local git hooks
    // during Decapod's internal push to avoid double-running pre-push hooks.
    let push_output = Command::new("git")
        .args([
            "-C",
            dir,
            "-c",
            "core.hooksPath=/dev/null",
            "push",
            "-u",
            "--",
            &publish_remote.url,
            &format!("{commit_hash}:refs/heads/{}", status.git.current_branch),
        ])
        .bounded_output(publication::NETWORK_TIMEOUT)
        .map_err(|_| DecapodError::ValidationError(
            "PUBLICATION_INCOMPLETE: push outcome is unknown; it may have reached the remote. Read back the target branch and retry publication safely. Do not force-push, delete the branch, or report success.".into()
        ))?;
    if !push_output.status.success() {
        return Err(DecapodError::ValidationError(publish_push_failure(
            &String::from_utf8_lossy(&push_output.stderr),
            &status.git.current_branch,
            &publish_remote.name,
        )));
    }

    // Read the exact push destination, not a possibly different fetch URL or
    // stale remote-tracking ref. A successful push alone is not publication proof.
    let proof = publication::verify_remote_with_options(
        repo_root,
        &publish_remote.url,
        &status.git.current_branch,
        &base_branch,
        &commit_hash,
        skip_validation,
    )
    .map_err(publication::after_push)?;
    let (pr_url, pr_reused, delivery_tier, mut warnings) = if let Some(slug) =
        github_repo_slug(&publication::redact_remote(&publish_remote.url))
    {
        let pr = publication::ensure_and_verify_pr_for_target(
            repo_root,
            &publish_remote.url,
            &slug,
            &status.git.current_branch,
            &base_branch,
            &proof,
            readiness.as_ref(),
            title.as_deref(),
            description.as_deref(),
            target_pr,
        )
        .map_err(publication::after_push)?;
        // The publisher's final admission callback rechecks remote and local
        // proof; failures there quarantine the existing PR before returning.
        let mut warnings = pr_admission_warnings(repo_root);
        if skip_validation {
            warnings.push(
                "skip_validation = true is enabled in accepted .decapod/config.toml: local validation and readiness gates were bypassed before GitHub PR submission; no passing validation proof was established."
                    .to_string(),
            );
        }
        if pr.draft {
            warnings.push(format!(
                "GitHub reports {} as a draft pull request. Mark it ready for review when appropriate.",
                pr.url
            ));
        }
        (
            Some(pr.url),
            pr.reused,
            DeliveryTier::ForgeAdmitted,
            warnings,
        )
    } else {
        let mut warnings = vec!["Branch verified remotely via pure Git readback (delivery_tier=git_published); forge PR admission is unavailable for this non-GitHub remote. This is not a forge-admitted PR.".to_string()];
        if skip_validation {
            warnings.push(
                "skip_validation = true is enabled in accepted .decapod/config.toml: local validation and readiness gates were bypassed before publication; no passing validation proof was established."
                    .to_string(),
            );
        }
        (None, false, DeliveryTier::GitPublished, warnings)
    };

    if pr_url.is_some()
        && let Some(handoff) = readiness.as_ref().and_then(|r| r.snapshot_handoff())
        && let Err(error) = crate::cleanup_published_readiness_snapshot(repo_root, handoff)
    {
        warnings.push(format!("Publication is verified; temporary snapshot cleanup needs recovery: {error}. Preserve handoff {}", handoff.display()));
    }
    let forge_admitted = delivery_tier == DeliveryTier::ForgeAdmitted && pr_url.is_some();
    Ok(PublishResult {
        branch: status.git.current_branch,
        commit_hash,
        remote_url: publication::redact_remote(&publish_remote.url),
        delivery_tier,
        remote_verified: true,
        git_published: true,
        forge_admitted,
        pr_verified: forge_admitted,
        pr_reused,
        mode,
        pr_url,
        warnings,
    })
}

fn task_id_branch_regex() -> &'static Regex {
    static TASK_ID_BRANCH_REGEX: OnceLock<Regex> = OnceLock::new();
    TASK_ID_BRANCH_REGEX.get_or_init(|| {
        Regex::new(r"(?i)(?<![a-z0-9])(?:aiml|apis|appl|arch|bend|bugs|cicd|code|data|desn|devx|docs|feat|fend|infr|lang|perf|plat|proj|r|refa|reft|root|secu|spec|test|todo|tool)[_-][a-z0-9]{6,}")
            .expect("static regex")
    })
}

pub fn extract_task_ids_from_branch(branch: &str) -> Vec<String> {
    // A task-shaped actor name belongs to the owner of a managed branch.
    // Keep the existing extractor for legacy unscoped refs.
    let scoped = branch.strip_prefix("agent/");
    let managed_topic = scoped.and_then(|scoped| scoped.split_once('/').map(|(_, topic)| topic));
    let topic = managed_topic.or(scoped).unwrap_or(branch);
    let re = task_id_branch_regex();
    let is_generated_id = |id: &str| {
        id.split_once(['_', '-']).is_some_and(|(_, body)| {
            // New TODO IDs use the first 16 characters of a Crockford ULID.
            body.len() == 16
                && matches!(body.as_bytes()[0], b'0'..=b'7')
                && body.bytes().all(|byte| {
                    b"0123456789abcdefghjkmnpqrstvwxyz".contains(&byte.to_ascii_lowercase())
                })
        })
    };
    let mut matches = re.find_iter(topic).filter_map(|m| m.ok()).peekable();
    let has_generated_subject = managed_topic.is_some()
        && matches
            .peek()
            .is_some_and(|m| m.start() == 0 && is_generated_id(m.as_str()));
    let mut out: Vec<String> = matches
        // After a generated subject, short hyphenated words are descriptive.
        // Keep explicit underscore IDs and other generated IDs for custody checks.
        .filter(|m| {
            !has_generated_subject
                || m.start() == 0
                || m.as_str().contains('_')
                || is_generated_id(m.as_str())
        })
        .map(|m| m.as_str().replace('-', "_").to_lowercase())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Local authorization/ownership only. Provider-owned validation performs its
/// material, history, spec and merge checks on the configured CI workers.
/// Exact clean source/base identity remains enforced by the transport itself.
#[allow(dead_code)]
pub(crate) fn verify_readiness_transport_prerequisites(
    repo_root: &Path,
) -> Result<(), DecapodError> {
    verify_readiness_transport_prerequisites_for_agent(repo_root, &crate::current_agent_id())
}

pub(crate) fn verify_readiness_transport_prerequisites_for_agent(
    repo_root: &Path,
    agent_id: &str,
) -> Result<(), DecapodError> {
    let status = get_workspace_status_for_actor(repo_root, agent_id)?;
    if !status.git.in_worktree || status.git.is_protected {
        return Err(DecapodError::ValidationError(
            "PUBLICATION_WORKBRANCH_REQUIRED: validate readiness in the governed feature worktree"
                .into(),
        ));
    }
    verify_trajectory_binding_for_readiness(repo_root, &status.git.current_branch)?;
    verify_current_governance_ownership(repo_root)?;
    verify_eval_gate_for_workspace(repo_root)
}

fn verify_eval_gate_for_workspace(repo_root: &Path) -> Result<(), DecapodError> {
    let _ = repo_root;
    Ok(())
}

/// Native readiness retains its existing full local publication verification.
/// No receipt is written and no Git ref is changed here.
#[allow(dead_code)]
pub(crate) fn verify_current_publication_prerequisites(
    repo_root: &Path,
) -> Result<(), DecapodError> {
    verify_current_publication_prerequisites_for_agent(repo_root, &crate::current_agent_id())
}

pub(crate) fn verify_spec_reviews(repo_root: &Path, base: &str) -> Result<(), DecapodError> {
    publication::verify_spec_reviews(repo_root, base)
}

/// Fast (<50ms) deterministic structural readiness preflight evaluated before
/// spawning multi-minute proof suites (`#2759`, `#2848`, `#2951`). Collects all
/// independent structural blockers (spec review freshness, stale specs manifest,
/// checkpoint coverage, disk headroom, and remote CLI fast preflight) in one
/// pass so operators can fix every structural prerequisite before re-running.
pub(crate) fn collect_fast_structural_readiness_errors(
    repo_root: &Path,
    check_manifest_freshness: bool,
) -> Vec<DecapodError> {
    let mut errors = Vec::new();
    let base = resolve_base_branch(repo_root, None);
    let Some(base_ref) = base_ref_for_branch(repo_root, &base) else {
        return errors;
    };
    let dir = repo_root.to_str().unwrap_or(".");
    match Command::new("git")
        .args(["-C", dir, "rev-parse", base_ref.as_str(), "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
    {
        Ok(same_commit) if same_commit.status.success() => {
            let stdout = String::from_utf8_lossy(&same_commit.stdout);
            let revs: Vec<&str> = stdout
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            if revs.len() == 2 && revs[0] == revs[1] {
                return errors;
            }
        }
        Ok(_) => {}
        Err(err) => {
            errors.push(DecapodError::IoError(err));
            return errors;
        }
    }
    // 1. Spec review freshness (`STALE_SPEC_REVIEW`, `SPEC_REVIEW_DISPOSITION_MISMATCH`, etc.)
    // Only fail fast when a governed plan exists with PR diff changes.
    match crate::plan_governance::load_plan(repo_root) {
        Ok(Some(_)) => {
            if let Err(err) = publication::verify_spec_reviews(repo_root, &base) {
                errors.push(err);
            }
        }
        Ok(None) => {}
        Err(err) => errors.push(err),
    }
    // 2. Checkpoint coverage and manifest freshness (only when caller did not ask
    // `--refresh-specs` to auto-heal generated projections first).
    if check_manifest_freshness {
        if let Ok(Some(manifest)) = project_specs::read_specs_manifest(repo_root)
            && let Ok(current_fp) = project_specs::repo_signal_fingerprint(repo_root)
            && manifest.repo_signal_fingerprint != current_fp
        {
            errors.push(DecapodError::ValidationError(format!(
                "STALE_SPECS_MANIFEST: .decapod/managed/specs/manifest.json repo_signal_fingerprint ({}) differs from current repository ({current_fp}). Run `decapod rpc --op specs.refresh` (or `decapod validate --refresh-specs`), update/review specs, checkpoint, and rerun `decapod validate`.",
                manifest.repo_signal_fingerprint
            )));
        }
        if repo_root.join(".decapod/governance.json").exists()
            && let Err(err) = crate::core::governance_document::verify_pr_continuation_for_target(
                repo_root, &base_ref, "HEAD", &base,
            )
        {
            errors.push(err);
        }
    }
    // 3. Fast (<50ms) disk-headroom preflight against the committed/default workspace
    //    reserve (plus optional `workspace.validate_headroom_bytes`) before spawning
    //    multi-minute local/dual-root suites or remote preflights (#2869).
    if let Ok(resolved_base) = Command::new("git")
        .args([
            "-C",
            dir,
            "rev-parse",
            "--verify",
            &format!("{base_ref}^{{commit}}"),
        ])
        .bounded_output(CONTROL_TIMEOUT)
        && resolved_base.status.success()
    {
        let base_commit = String::from_utf8_lossy(&resolved_base.stdout)
            .trim()
            .to_owned();
        if !base_commit.is_empty()
            && let Err(err) = crate::core::workspace_capacity::require_validate_disk_headroom(
                repo_root,
                &base_commit,
            )
        {
            errors.push(err);
        }
    }
    // 4. Fast fail-closed local pre-push preflight for remote source-CI repos (#2848):
    //    verify required `.decapod/governance.json` structural sections (`claims`,
    //    `sections.plan`, `sections.trajectory`) and run `cargo fmt --all -- --check`
    //    when Rust files changed before queueing multi-platform remote CI workflows.
    //    Strictly fail-fast; remote CI remains the sole publication authority.
    let uses_remote_preflight = crate::cli::DecapodProjectConfig::load(repo_root)
        .map(|cfg| {
            cfg.proof.validation_github_actions_preflights
                || cfg.proof.validation_buildkite_preflights
        })
        .unwrap_or(false);
    if uses_remote_preflight
        && let Err(err) =
            crate::core::validation_runtime::local_preflight::verify_remote_cli_fast_preflight(
                repo_root, &base_ref,
            )
    {
        errors.push(err);
    }
    errors
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn verify_fast_structural_readiness_prerequisites(
    repo_root: &Path,
    check_manifest_freshness: bool,
) -> Result<(), DecapodError> {
    let mut errors = collect_fast_structural_readiness_errors(repo_root, check_manifest_freshness);
    if errors.is_empty() {
        return Ok(());
    }
    if errors.len() == 1 {
        return Err(errors.remove(0));
    }
    let combined = errors
        .into_iter()
        .map(|e| e.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    Err(DecapodError::ValidationError(combined))
}

pub(crate) fn verify_current_publication_prerequisites_for_agent(
    repo_root: &Path,
    agent_id: &str,
) -> Result<(), DecapodError> {
    let status = get_workspace_status_for_actor(repo_root, agent_id)?;
    if !status.git.in_worktree || status.git.is_protected {
        return Err(DecapodError::ValidationError(
            "PUBLICATION_WORKBRANCH_REQUIRED: validate readiness in the governed feature worktree"
                .into(),
        ));
    }
    verify_trajectory_binding_for_readiness(repo_root, &status.git.current_branch)?;
    verify_current_governance_for_publish(repo_root)?;
    verify_eval_gate_for_workspace(repo_root)?;
    ensure_validation_artifacts_staged(repo_root)?;
    let base = resolve_base_branch(repo_root, None);
    ensure_required_governance_artifacts_in_pr(repo_root, &base)?;
    ensure_material_specs_change_in_pr(repo_root, &base)?;
    ensure_managed_spec_projections_in_pr(repo_root, &base)?;
    publication::verify_spec_reviews(repo_root, &base)?;
    let output = Command::new("git")
        .current_dir(repo_root)
        .args(["rev-parse", "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(
            "READINESS_HEAD_MISSING".into(),
        ));
    }
    let head = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    publication::verify_committed_bundle(repo_root, &head)?;
    check_merge_conflicts(repo_root, &base)
}

/// Existing governance-artifacts CI recipe calls this on its clean private
/// clone, before health can initialize a different trajectory. It never submits
/// CI, mutates governance, imports a receipt, or authorizes publication itself.
pub(crate) fn verify_provider_publication_material(
    repo_root: &Path,
    base: &str,
    head: &str,
    target: &str,
) -> Result<(), DecapodError> {
    let oid = |value: &str| {
        matches!(value.len(), 40 | 64)
            && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            && value.bytes().any(|byte| byte != b'0')
    };
    if !oid(base) || !oid(head) || base.len() != head.len() || target.is_empty() {
        return Err(DecapodError::ValidationError(
            "PUBLICATION_MATERIAL_BINDING_REQUIRED: use immutable base/head commit IDs and the declared target branch".into(),
        ));
    }
    let verify_base = || -> Result<(), DecapodError> {
        let reference = base_ref_for_branch(repo_root, target).ok_or_else(|| {
            DecapodError::ValidationError("PUBLICATION_MATERIAL_BASE_MISSING".into())
        })?;
        let output = Command::new("git")
            .current_dir(repo_root)
            .args([
                "--no-replace-objects",
                "rev-parse",
                "--verify",
                &format!("{reference}^{{commit}}"),
            ])
            .bounded_output(CONTROL_TIMEOUT)?;
        let resolved = String::from_utf8_lossy(&output.stdout);
        let observed = output.status.success().then(|| resolved.trim());
        if observed != Some(base) {
            return Err(DecapodError::ValidationError(format!(
                "PUBLICATION_MATERIAL_BASE_CHANGED: expected event base {base}, but {reference} resolves to {}. Verify current publication material in a new run against the accepted target.",
                observed.unwrap_or("no commit")
            )));
        }
        Ok(())
    };
    verify_base()?;
    publication::verify_committed_bundle(repo_root, head)?;
    verify_current_governance_for_publish(repo_root)?;
    publication::verify_spec_reviews(repo_root, base)?;
    ensure_validation_artifacts_staged(repo_root)?;
    ensure_required_governance_artifacts_in_pr(repo_root, target)?;
    ensure_material_specs_change_in_pr(repo_root, target)?;
    ensure_managed_spec_projections_in_pr(repo_root, target)?;
    check_merge_conflicts_for_branch(repo_root, target, head)?;
    verify_base()?;
    publication::verify_committed_bundle(repo_root, head)
}

pub fn verify_workunit_gate_for_publish(
    repo_root: &Path,
    branch: &str,
) -> Result<(), DecapodError> {
    let task_ids = extract_task_ids_from_branch(branch);
    if task_ids.is_empty() {
        return Ok(());
    }

    for task_id in task_ids {
        let path = workunit::workunit_path(repo_root, &task_id)?;
        if !path.exists() {
            return Err(DecapodError::ValidationError(format!(
                "Cannot publish: missing required workunit manifest for task '{}' at {}.",
                task_id,
                path.display()
            )));
        }
        let manifest = workunit::load_workunit(repo_root, &task_id)?;
        if manifest.status != WorkUnitStatus::Verified {
            return Err(DecapodError::ValidationError(format!(
                "Cannot publish: workunit '{}' is not VERIFIED (current {:?}).",
                task_id, manifest.status
            )));
        }
        workunit::validate_verified_manifest(repo_root, &manifest)?;
        workunit::verify_capsule_policy_lineage_for_task(repo_root, &manifest)?;
    }

    Ok(())
}

/// Verify the durable publication binding for a task-owned branch.
///
/// Workunit manifests, context capsules and the checked-in trajectory retain
/// execution history. They cannot replace current code-bound full-suite proof.
/// Preparation checks ownership and explicit human blockers, not an unbound
/// historical proof aggregate. The fresh complete source suite is mandatory at
/// the final readiness boundary; a failed prior attempt must remain retryable.
pub(crate) fn verify_trajectory_binding_for_readiness(
    repo_root: &Path,
    branch: &str,
) -> Result<(), DecapodError> {
    load_readiness_trajectory_binding(repo_root, branch).map(|_| ())
}

fn load_readiness_trajectory_binding(
    repo_root: &Path,
    branch: &str,
) -> Result<Option<trajectory::TrajectoryArtifact>, DecapodError> {
    let task_ids = extract_task_ids_from_branch(branch);
    if task_ids.is_empty() {
        return Ok(None);
    }

    let trajectory = trajectory::load_trajectory_cookie(repo_root)?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: missing trajectory cookie at {}.",
            trajectory::trajectory_cookie_path(repo_root).display()
        ))
    })?;

    if !trajectory.blockers.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot publish: trajectory '{}' has blockers: {}.",
            trajectory.run_id,
            trajectory.blockers.join("; ")
        )));
    }

    for task_id in task_ids {
        if trajectory.task_id.as_deref() != Some(task_id.as_str()) {
            return Err(DecapodError::ValidationError(format!(
                "Cannot publish: trajectory '{}' is bound to task {:?}, expected '{}'.",
                trajectory.run_id, trajectory.task_id, task_id
            )));
        }
    }

    Ok(Some(trajectory))
}

/// Legacy conservative journal check. It does not establish full readiness.
/// Public validate/publish instead check binding plus fresh code-bound evidence,
/// so retaining an accurately failed historical attempt cannot deadlock retry.
pub fn verify_trajectory_gate_for_publish(
    repo_root: &Path,
    branch: &str,
) -> Result<(), DecapodError> {
    let Some(trajectory) = load_readiness_trajectory_binding(repo_root, branch)? else {
        return Ok(());
    };
    match trajectory.proof_status {
        trajectory::TrajectoryProofStatus::Failed
        | trajectory::TrajectoryProofStatus::NoChecksRun
        | trajectory::TrajectoryProofStatus::Unavailable => {
            Err(DecapodError::ValidationError(format!(
                "Cannot publish: trajectory '{}' has insufficient proof status {:?}.",
                trajectory.run_id, trajectory.proof_status
            )))
        }
        trajectory::TrajectoryProofStatus::Passed | trajectory::TrajectoryProofStatus::Partial => {
            Ok(())
        }
    }
}

/// Verify the legacy project-prerequisite receipt and its trajectory binding.
/// This remains useful preparation evidence, but never authorizes publication.
/// Full validate/publish use current governance plus exact full-suite readiness.
pub fn verify_validation_artifacts_for_publish(repo_root: &Path) -> Result<(), DecapodError> {
    let trajectory = trajectory::load_trajectory_cookie(repo_root)?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: missing trajectory cookie at {}.",
            trajectory::trajectory_cookie_path(repo_root).display()
        ))
    })?;
    let receipt_value = crate::core::governance_document::read_section(repo_root, "validation")?
        .ok_or_else(|| {
            DecapodError::ValidationError(
                "Cannot publish: missing governance validation section; rerun `decapod validate`."
                    .into(),
            )
        })?;
    let receipt: crate::core::validate::ValidationReceipt = serde_json::from_value(receipt_value)
        .map_err(|error| {
        DecapodError::ValidationError(format!(
            "Cannot publish: invalid governance validation section: {error}"
        ))
    })?;
    receipt.validate_integrity()?;
    let active_epoch = crate::core::validation_epoch::active_validation_epoch(repo_root)?;
    if receipt.validation_epoch != active_epoch
        || receipt.repo_signal_fingerprint != project_specs::repo_signal_fingerprint(repo_root)?
        || receipt.decapod_release != entrypoint_integrity::RELEASE_VERSION
    {
        return Err(DecapodError::ValidationError(
            "STALE_PUBLICATION_VALIDATION: code, living specs, or evaluator changed since validation. Review the affected specs, refresh through `decapod rpc --op specs.refresh`, and rerun `decapod validate`.".into(),
        ));
    }
    // Receipt commits may follow the validated commit, but a receipt from an
    // unrelated history (or an unresolved revision) cannot prove this branch.
    if !matches!(receipt.git_revision.len(), 40 | 64)
        || !receipt.git_revision.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(DecapodError::ValidationError("STALE_PUBLICATION_REVISION: validation must name a resolved commit. Rerun `decapod validate`.".into()));
    }
    let ancestor = Command::new("git")
        .current_dir(repo_root)
        .args(["merge-base", "--is-ancestor", &receipt.git_revision, "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !ancestor.status.success() {
        return Err(DecapodError::ValidationError("STALE_PUBLICATION_REVISION: validation is not bound to this commit history. Rerun `decapod validate`.".into()));
    }
    if receipt.trajectory_run_id.as_deref() != Some(trajectory.run_id.as_str())
        || receipt.trajectory_artifact_hash.as_deref() != Some(trajectory.artifact_hash.as_str())
    {
        return Err(DecapodError::ValidationError(
            "Cannot publish: validation receipt is not bound to the current trajectory artifact."
                .to_string(),
        ));
    }
    verify_current_governance_for_publish(repo_root)
}

/// Current governance obligations shared by full validation and publication.
/// This preserves plan, task, claims, decisions and historical custody without using a
/// legacy project-check receipt as authority for the full source-CI verdict.
fn verify_current_governance_ownership(
    repo_root: &Path,
) -> Result<trajectory::TrajectoryArtifact, DecapodError> {
    let trajectory = trajectory::load_trajectory_cookie(repo_root)?.ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: missing trajectory cookie at {}.",
            trajectory::trajectory_cookie_path(repo_root).display()
        ))
    })?;
    let plan = plan_governance::load_plan(repo_root)?.ok_or_else(|| {
        DecapodError::ValidationError(
            "Cannot publish: missing governed plan; run `decapod govern plan init`.".into(),
        )
    })?;
    if !trajectory
        .task_id
        .as_ref()
        .is_some_and(|task| plan.todo_ids.contains(task))
    {
        return Err(DecapodError::ValidationError("STALE_PUBLICATION_TASK: plan and trajectory must bind the same current todo. Update the governed plan and rerun validation.".into()));
    }
    plan_governance::ensure_instruction_ready_at(
        repo_root,
        &plan,
        crate::core::validation_rules::EvaluationPhase::Publication,
        "PUBLICATION_DECISION_REQUIRED",
    )?;
    Ok(trajectory)
}

pub fn verify_current_governance_for_publish(repo_root: &Path) -> Result<(), DecapodError> {
    verify_current_governance_ownership(repo_root)?;
    for (path, present) in [
        (
            ".decapod/governance.json#/sections/plan",
            plan_governance::load_plan(repo_root)?.is_some(),
        ),
        (
            ".decapod/governance.json#/claims",
            research_claims::load_and_validate(repo_root)?.is_some(),
        ),
    ] {
        if !present {
            return Err(DecapodError::ValidationError(format!(
                "Cannot publish: required governance artifact is missing or invalid: {path}. Run `decapod govern artifacts inventory --repair`, then rerun the inventory command before publication."
            )));
        }
    }
    Ok(())
}

fn ensure_validation_artifacts_staged(repo_root: &Path) -> Result<(), DecapodError> {
    let dir = repo_root.to_str().unwrap_or(".");
    for path in REQUIRED_PR_GOVERNANCE_ARTIFACTS {
        let output = Command::new("git")
            .args([
                "-C",
                dir,
                "ls-files",
                "--cached",
                "--error-unmatch",
                "--",
                path,
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if !output.status.success() {
            return Err(DecapodError::ValidationError(format!(
                "Cannot publish: required validation artifact was not staged: {path}"
            )));
        }
    }
    let unstaged = Command::new("git")
        .current_dir(repo_root)
        .args(["diff", "--quiet", "--"])
        .args(REQUIRED_PR_GOVERNANCE_ARTIFACTS)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !unstaged.status.success() {
        return Err(DecapodError::ValidationError("UNSTAGED_GOVERNANCE_ARTIFACT: required artifact bytes differ from the index. Stage the current validated bundle before publication.".into()));
    }
    Ok(())
}

/// Require the normalized document in the PR delta and current-governance
/// admission against the accepted base. Fresh workstreams retain strict commit
/// history; inherited accepted context uses current exact-head proof, without
/// upgrading absent historical checkpoints. Receipt/trajectory binding is
/// checked independently by
/// [`verify_validation_artifacts_for_publish`].
pub fn ensure_required_governance_artifacts_in_pr(
    repo_root: &Path,
    base_branch: &str,
) -> Result<(), DecapodError> {
    let base_ref = base_ref_for_branch(repo_root, base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: base branch '{base_branch}' is not available locally; fetch it before checking required PR governance artifacts."
        ))
    })?;

    let inventory =
        crate::core::governance_artifacts::inventory(repo_root, Some(base_branch), false)?;
    // Both native and provider publication execute the complete readiness
    // boundary after these material prerequisites. A legacy project-check
    // receipt is preparation evidence, not that boundary's result: requiring
    // it here makes native validation depend on its own eventual success.
    // Full readiness emits an immutable receipt outside the frozen candidate.
    // Still reject malformed/unreadable configuration rather than treating it
    // as permission to skip policy parsing.
    match std::fs::symlink_metadata(repo_root.join(".decapod/config.toml")) {
        Ok(_) => {
            crate::cli::DecapodProjectConfig::load(repo_root)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let local_receipt_path = format!(
        "{}#/sections/validation",
        crate::core::governance_document::GOVERNANCE_PATH
    );
    let incomplete: Vec<String> = inventory
        .artifacts
        .iter()
        .filter(|artifact| artifact.path != local_receipt_path)
        .filter(|artifact| !artifact.present || !artifact.valid)
        .map(|artifact| {
            let reason = if !artifact.present {
                "missing"
            } else {
                artifact.schema_error.as_deref().unwrap_or("invalid")
            };
            format!("{} ({reason})", artifact.path)
        })
        .collect();
    if !incomplete.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot publish: required governance artifacts are missing or invalid: {}. Run `decapod govern artifacts inventory --repair` then re-validate.",
            incomplete.join(", ")
        )));
    }

    // The document participates once in the PR delta. Checkpoint verification
    // below separately proves each authored commit, including intermediate work.
    let dir = repo_root.to_str().unwrap_or(".");
    let output = Command::new("git")
        .args([
            "-C",
            dir,
            "diff",
            "--name-only",
            &format!("{base_ref}...HEAD"),
            "--",
        ])
        .args(REQUIRED_PR_GOVERNANCE_ARTIFACTS)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot publish: failed to inspect the PR diff against '{base_ref}': {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let changed: std::collections::HashSet<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
    let missing: Vec<&str> = REQUIRED_PR_GOVERNANCE_ARTIFACTS
        .iter()
        .copied()
        .filter(|path| !changed.contains(*path))
        .collect();
    if !missing.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot publish: required governance artifacts are not included in the PR diff against '{base_ref}': {}. Current publication material must include the normalized governance document.",
            missing.join(", ")
        )));
    }

    crate::core::governance_document::verify_pr_continuation_for_target(
        repo_root,
        &base_ref,
        "HEAD",
        base_branch,
    )?;

    Ok(())
}

/// Require at least one material living-spec rewrite in the PR diff.
///
/// `decapod rpc --op specs.refresh` and fingerprint attestation updates are
/// necessary but insufficient: each PR must mutate authored prose under
/// `.decapod/managed/specs/*.md` (not only auto-generated attestation /
/// capability blocks). See GitHub #1183.
pub fn ensure_material_specs_change_in_pr(
    repo_root: &Path,
    base_branch: &str,
) -> Result<(), DecapodError> {
    let base_ref = base_ref_for_branch(repo_root, base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: base branch '{base_branch}' is not available locally; fetch it before checking material living-spec rewrites."
        ))
    })?;

    // Same commit as base: nothing to publish as a PR delta.
    let dir = repo_root.to_str().unwrap_or(".");
    let same_commit = Command::new("git")
        .args(["-C", dir, "rev-parse", base_ref.as_str(), "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if same_commit.status.success() {
        let stdout = String::from_utf8_lossy(&same_commit.stdout);
        let revs: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if revs.len() == 2 && revs[0] == revs[1] {
            return Ok(());
        }
    }

    project_specs::verify_spec_materiality_or_reviewed_attestation(repo_root, &base_ref, None)
        .map(|_| ())
        .map_err(|err| DecapodError::ValidationError(format!("Cannot publish: {err}")))
}

/// List paths changed in `base_ref...HEAD`.
pub fn pr_changed_paths(repo_root: &Path, base_ref: &str) -> Result<Vec<String>, DecapodError> {
    let dir = repo_root.to_str().unwrap_or(".");
    let output = Command::new("git")
        .args([
            "-C",
            dir,
            "diff",
            "--name-only",
            &format!("{base_ref}...HEAD"),
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Cannot inspect PR diff against '{base_ref}': {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

fn path_is_managed_spec(path: &str) -> bool {
    path == project_specs::LOCAL_PROJECT_SPECS_DIR
        || path.starts_with(&format!("{}/", project_specs::LOCAL_PROJECT_SPECS_DIR))
}

fn path_is_code_related(path: &str) -> bool {
    matches!(
        crate::core::dirty_classification::classify_path(path, &[]),
        crate::core::dirty_classification::DirtyFileClass::UserAuthored
    )
}

/// When a PR changes implementation files, the managed spec bundle must travel
/// in the same diff. Projections generated on a later root-checkout cleanup
/// are the GitHub #1255 failure mode.
pub fn ensure_managed_spec_projections_in_pr(
    repo_root: &Path,
    base_branch: &str,
) -> Result<(), DecapodError> {
    let base_ref = base_ref_for_branch(repo_root, base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "Cannot publish: base branch '{base_branch}' is not available locally; fetch it before checking managed spec projections."
        ))
    })?;

    let dir = repo_root.to_str().unwrap_or(".");
    let same_commit = Command::new("git")
        .args(["-C", dir, "rev-parse", base_ref.as_str(), "HEAD"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if same_commit.status.success() {
        let stdout = String::from_utf8_lossy(&same_commit.stdout);
        let revs: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if revs.len() == 2 && revs[0] == revs[1] {
            return Ok(());
        }
    }

    let changed = pr_changed_paths(repo_root, &base_ref)?;
    let has_code = changed.iter().any(|path| path_is_code_related(path));
    if !has_code {
        return Ok(());
    }
    if changed.iter().any(|path| path_is_managed_spec(path)) {
        return Ok(());
    }
    if let Ok(project_specs::SpecMaterialityVerdict {
        outcome: project_specs::SpecMaterialityOutcome::ReviewedUnchangedAttested { .. },
        ..
    }) =
        project_specs::verify_spec_materiality_or_reviewed_attestation(repo_root, &base_ref, None)
        && let Ok(Some(manifest)) = project_specs::read_specs_manifest(repo_root)
        && let Ok(current_fp) = project_specs::repo_signal_fingerprint(repo_root)
        && manifest.repo_signal_fingerprint == current_fp
    {
        return Ok(());
    }

    Err(DecapodError::ValidationError(format!(
        "Cannot publish: code-related changes versus '{base_ref}' are missing the managed spec projections that belong in the same PR. \
Include `.decapod/managed/specs/*` (authored living-spec rewrite plus `decapod rpc --op specs.refresh`) in this workspace commit. \
Do not generate those files later from the protected root checkout (workspace_required / GitHub #1255)."
    )))
}

pub fn get_allowed_ops(status: &WorkspaceStatus) -> Vec<AllowedOp> {
    let mut ops = vec![];

    if status.git.is_protected {
        ops.push(AllowedOp {
            op: "workspace.ensure".to_string(),
            reason: "Create isolated working branch (cannot work on protected branch)".to_string(),
            required_params: vec!["branch".to_string()],
        });
    } else {
        ops.push(AllowedOp {
            op: "todo.list".to_string(),
            reason: "Workspace ready for work".to_string(),
            required_params: vec![],
        });
    }

    ops.push(AllowedOp {
        op: "workspace.status".to_string(),
        reason: "Check workspace state".to_string(),
        required_params: vec![],
    });

    ops
}

/// Workspace pruned record
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PrunedWorkspace {
    /// Stable relative path or redacted external path of the pruned workspace.
    pub path: String,
    /// Reason for pruning: branch_deleted, no_matching_task, task_completed, no_active_claim, not_registered
    pub reason: String,
}

/// Workspace that was identified as stale but intentionally preserved.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SkippedWorkspace {
    /// Stable relative path or redacted external path of the preserved workspace.
    pub path: String,
    /// Why automatic cleanup was skipped.
    pub reason: String,
    /// Actionable explanation for the operator or agent.
    pub detail: String,
}

/// Result of a stale workspace cleanup pass.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WorkspacePruneReport {
    pub pruned: Vec<PrunedWorkspace>,
    pub skipped: Vec<SkippedWorkspace>,
}

/// Prune stale/unused agent workspaces
pub fn prune_workspaces(
    repo_root: &Path,
    force: bool,
) -> Result<Vec<PrunedWorkspace>, DecapodError> {
    Ok(prune_workspaces_report(repo_root, force)?.pruned)
}

/// Prune stale/unused agent workspaces and report candidates preserved by safety gates.
pub fn prune_workspaces_report(
    repo_root: &Path,
    force: bool,
) -> Result<WorkspacePruneReport, DecapodError> {
    let process_dir = std::env::current_dir().ok();
    prune_workspaces_report_with_process_dir(repo_root, force, process_dir.as_deref())
}

fn prune_workspaces_report_with_process_dir(
    repo_root: &Path,
    force: bool,
    process_dir: Option<&Path>,
) -> Result<WorkspacePruneReport, DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let workspaces_dir = main_repo.join(".decapod").join("workspaces");
    let store_root = main_repo.join(".decapod").join("data");
    let is_cloud = crate::core::cloud_workspace::is_cloud_project(&main_repo);
    if !is_cloud && crate::core::cloud_workspace::is_cloud_project(repo_root) {
        return Err(DecapodError::ValidationError(
            "CLOUD_WORKSPACE_CUTOVER_PRUNE_UNAVAILABLE: run workspace prune from the accepted Local checkout".into(),
        ));
    }
    let external_bindings = if !is_cloud && store_root.exists() {
        todo::list_externally_provisioned_bindings(&store_root).unwrap_or_default()
    } else {
        vec![]
    };
    let external_worktree_ids: HashSet<String> = external_bindings
        .iter()
        .map(|binding| binding.worktree_id.clone())
        .collect();

    if !workspaces_dir.is_dir() && external_worktree_ids.is_empty() {
        return Ok(WorkspacePruneReport {
            pruned: vec![],
            skipped: vec![],
        });
    }

    let canonical_main = main_repo.canonicalize().map_err(DecapodError::IoError)?;
    if workspaces_dir.is_dir()
        && workspaces_dir
            .canonicalize()
            .map_err(DecapodError::IoError)?
            != canonical_main.join(".decapod").join("workspaces")
    {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_OWNERSHIP_UNVERIFIED: managed workspace parent resolves outside the repository; no workspaces were removed".into(),
        ));
    }

    // 1) Parse all current git worktrees
    let worktrees_output = Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "worktree",
            "list",
            "--porcelain",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !worktrees_output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed to list git worktrees: {}",
            String::from_utf8_lossy(&worktrees_output.stderr)
        )));
    }

    struct WorktreeInfo {
        branch: Option<String>,
        head: Option<String>,
    }

    // Index the Git snapshot once instead of resolving every registered path
    // again for each directory entry. Keep the first record for any alias.
    let mut worktrees = HashMap::new();
    let mut current_path = None;
    let mut current_branch = None;
    let mut current_head = None;

    for line in String::from_utf8_lossy(&worktrees_output.stdout).lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(path) = current_path.take() {
                worktrees.entry(path).or_insert(WorktreeInfo {
                    branch: current_branch.take(),
                    head: current_head.take(),
                });
            }
            current_path = Some(normalize_path_for_compare(Path::new(p.trim())));
        } else if let Some(b) = line.strip_prefix("branch ") {
            current_branch = Some(b.trim().to_string());
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            current_head = Some(h.trim().to_string());
        }
    }
    if let Some(path) = current_path {
        worktrees.entry(path).or_insert(WorktreeInfo {
            branch: current_branch,
            head: current_head,
        });
    }

    // 2) Get all tasks from todo database (skip SQLite entirely under Cloud backend)
    let tasks = if !is_cloud && store_root.exists() {
        todo::list_tasks(&store_root, None, None, None, None, None)?
    } else {
        vec![]
    };

    // Local clones are absent from Git's worktree list, but active task
    // claims protect them even before registration and during --force.
    let active_refs: Vec<AssignedTodoRef> = tasks
        .iter()
        .filter(|task| {
            !task.assigned_to.is_empty() && !matches!(task.status.as_str(), "done" | "archived")
        })
        .map(|task| AssignedTodoRef {
            id: task.id.clone(),
            hash: task.hash.clone(),
        })
        .collect();

    let mut pruned = Vec::new();
    let mut skipped = Vec::new();
    let mut visited_paths: HashSet<String> = HashSet::new();
    // 3) Iterate over the directory entries under .decapod/workspaces/
    let dir_entries: Vec<_> = if workspaces_dir.is_dir() {
        std::fs::read_dir(&workspaces_dir)
            .map_err(DecapodError::IoError)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(DecapodError::IoError)?
    } else {
        vec![]
    };
    for entry in dir_entries {
        let dir_path = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let persisted_path =
            path_policy::normalize_persisted_path(repo_root, &dir_path.to_string_lossy());

        // Safety safeguard: never prune the workspace containing the process cwd.
        let normalized_dir = normalize_path_for_compare(&dir_path);
        visited_paths.insert(normalized_dir.clone());
        let process_is_inside_candidate = process_is_inside_workspace(process_dir, &dir_path);
        if process_is_inside_candidate {
            skipped.push(SkippedWorkspace {
                path: persisted_path.clone(),
                reason: "current_workspace".to_string(),
                detail: "workspace contains the current process; rerun prune from the host checkout after leaving this workspace so Git can release the branch".to_string(),
            });
            continue;
        }

        // Retirement ownership guardrail (#2215): never delete or run
        // `git worktree remove` on externally provisioned worktrees, even with --force.
        if !external_worktree_ids.is_empty() {
            let candidate_id = observe_checkout(&dir_path).worktree_id;
            if !candidate_id.is_empty() && external_worktree_ids.contains(&candidate_id) {
                skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "externally_owned".to_string(),
                    detail: "workspace is externally provisioned; Decapod never deletes externally owned worktrees, branches, or uncommitted files. Run `decapod workspace detach` to release custody binding only.".to_string(),
                });
                continue;
            }
        }

        let dir_name = dir_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        let active_claim = branch_contains_any_todo_id_or_hash(&dir_name, &active_refs);

        // Check if registered as a worktree in git
        let matching_wt = worktrees.get(&normalized_dir);
        let ownership = match crate::core::workspace_lifecycle::acquire(&main_repo, &dir_path) {
            Ok(owned) => owned,
            Err(error) => {
                skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "workspace_lifecycle_busy".into(),
                    detail: error.to_string(),
                });
                continue;
            }
        };
        if active_claim {
            // A producer-held invocation lease proves whether a container.run
            // caller still exists. Reconcile its abandoned container separately
            // while retaining every active-task workspace file. Interactive
            // launch hints do not hold that lease and are not reclaimed here.
            let recovery = ownership
                .as_ref()
                .filter(|owned| owned.producer_lease() && owned.container_expected())
                .map(|owned| {
                    owned.container_runtime().and_then(|runtime| {
                        container_runtime::remove_workspace_containers_for_invocation(
                            runtime,
                            &dir_path,
                            Some(owned.invocation()),
                        )
                    })
                });
            let detail = match recovery {
                Some(Ok(())) => "abandoned invocation container reconciled; active task files preserved".to_string(),
                Some(Err(error)) => format!("active task files preserved; abandoned container recovery remains blocked: {error}"),
                None => "workspace belongs to an active task claim; release or complete the claim before pruning".to_string(),
            };
            skipped.push(SkippedWorkspace {
                path: persisted_path,
                reason: "active_claim".into(),
                detail,
            });
            continue;
        }
        // --force relaxes cleanliness, never ownership. A name alone, an
        // arbitrary Dockerfile, or a symlink into another checkout is not a
        // registration. Even a full completed-task ID in the directory name
        // is not evidence that Decapod owns the files within it.
        if entry
            .file_type()
            .map_err(DecapodError::IoError)?
            .is_symlink()
            || (matching_wt.is_none() && ownership.is_none())
        {
            skipped.push(SkippedWorkspace {
                path: persisted_path, reason: "unregistered_workspace".into(),
                detail: "workspace ownership is unverified; --force does not authorize deleting unrelated directories. Inspect and preserve or remove this directory explicitly".into(),
            });
            continue;
        }

        let mut is_stale = false;
        let mut prune_reason = String::new();

        if let Some(wt) = matching_wt {
            // Check branch existence
            if let Some(ref_name) = &wt.branch {
                let show_ref_out = Command::new("git")
                    .args([
                        "-C",
                        main_repo.to_str().unwrap_or("."),
                        "show-ref",
                        "--verify",
                        "--quiet",
                        ref_name,
                    ])
                    .bounded_output(CONTROL_TIMEOUT);

                let branch_exists = match show_ref_out {
                    Ok(out) if out.status.success() => true,
                    Ok(out) if out.status.code() == Some(1) => false,
                    result => {
                        let detail = match result {
                            Ok(out) => String::from_utf8_lossy(&out.stderr).into_owned(),
                            Err(error) => error.to_string(),
                        };
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.clone(),
                            reason: "branch_status_unavailable".into(),
                            detail: format!(
                                "could not establish branch state; workspace preserved: {detail}"
                            ),
                        });
                        continue;
                    }
                };

                if !branch_exists {
                    is_stale = true;
                    prune_reason = "branch_deleted".to_string();
                } else {
                    // Branch exists, check matching tasks
                    let mut matched_tasks = Vec::new();
                    for t in &tasks {
                        if !t.hash.is_empty() {
                            let hash_lower = t.hash.to_lowercase();
                            let dir_lower = dir_name.to_lowercase();
                            let branch_lower = ref_name.to_lowercase();
                            if dir_lower.contains(&hash_lower) || branch_lower.contains(&hash_lower)
                            {
                                matched_tasks.push(t);
                            }
                        }
                    }

                    let mut potential_stale = false;
                    if matched_tasks.is_empty() {
                        potential_stale = true;
                        prune_reason = "no_matching_task".to_string();
                    } else {
                        // Check status of matched tasks
                        let all_completed = matched_tasks
                            .iter()
                            .all(|t| t.status == "done" || t.status == "archived");
                        let no_active_claim =
                            matched_tasks.iter().all(|t| t.assigned_to.is_empty());

                        if all_completed {
                            potential_stale = true;
                            prune_reason = "task_completed".to_string();
                        } else if no_active_claim {
                            potential_stale = true;
                            prune_reason = "no_active_claim".to_string();
                        }
                    }

                    if potential_stale {
                        let is_merged = Command::new("git")
                            .args([
                                "-C",
                                main_repo.to_str().unwrap_or("."),
                                "rev-parse",
                                ref_name,
                            ])
                            .bounded_output(CONTROL_TIMEOUT)
                            .ok()
                            .filter(|o| o.status.success())
                            .map(|o| {
                                let commit_hash =
                                    String::from_utf8_lossy(&o.stdout).trim().to_string();
                                is_commit_in_protected_branch(&main_repo, &commit_hash)
                            })
                            .unwrap_or(false);
                        if is_merged {
                            is_stale = true;
                        }
                    }
                }
            } else {
                // No branch associated (detached HEAD) -> if no task matches it, prune it
                let mut matched_tasks = Vec::new();
                for t in &tasks {
                    if !t.hash.is_empty() {
                        let hash_lower = t.hash.to_lowercase();
                        let dir_lower = dir_name.to_lowercase();
                        if dir_lower.contains(&hash_lower) {
                            matched_tasks.push(t);
                        }
                    }
                }
                let mut potential_stale = false;
                if matched_tasks.is_empty() {
                    potential_stale = true;
                    prune_reason = "no_matching_task".to_string();
                } else {
                    let all_completed = matched_tasks
                        .iter()
                        .all(|t| t.status == "done" || t.status == "archived");
                    let no_active_claim = matched_tasks.iter().all(|t| t.assigned_to.is_empty());
                    if all_completed {
                        potential_stale = true;
                        prune_reason = "task_completed".to_string();
                    } else if no_active_claim {
                        potential_stale = true;
                        prune_reason = "no_active_claim".to_string();
                    }
                }

                if potential_stale {
                    let is_merged = wt.head.as_ref().is_some_and(|commit_hash| {
                        is_commit_in_protected_branch(&main_repo, commit_hash)
                    });
                    if is_merged {
                        is_stale = true;
                    }
                }
            }
        } else {
            // Case A: Not registered in git worktrees
            is_stale = true;
            prune_reason = "not_registered".to_string();
        }

        if is_stale {
            if !force {
                if matching_wt.is_none() {
                    skipped.push(SkippedWorkspace {
                        path: persisted_path.clone(),
                        reason: "unregistered_workspace".to_string(),
                        detail: "workspace directory is not registered with git; inspect it and rerun with --force only after preserving any needed files".to_string(),
                    });
                    continue;
                }

                match worktree_is_dirty(&dir_path) {
                    Ok(true) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.clone(),
                            reason: "dirty_workspace".to_string(),
                            detail: "workspace contains tracked or untracked changes; preserve or review them before rerunning with --force".to_string(),
                        });
                        continue;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.clone(),
                            reason: "workspace_status_unavailable".to_string(),
                            detail: format!(
                                "could not establish that the workspace is clean: {error}; rerun after inspection or use --force deliberately"
                            ),
                        });
                        continue;
                    }
                }
            }

            // A daemon-owned container can outlive an interrupted client.
            // Preserve the workspace and report recovery failure rather than
            // deleting data still mounted by a container.
            let container_cleanup = if let Some(owned) = ownership.as_ref() {
                if owned.container_expected() {
                    owned.container_runtime().and_then(|runtime| {
                        container_runtime::remove_workspace_containers_for_invocation(
                            runtime,
                            &dir_path,
                            Some(owned.invocation()),
                        )
                    })
                } else {
                    Ok(())
                }
            } else {
                reconcile_workspace_containers(
                    &dir_path,
                    Err(DecapodError::NotFound("runtime provenance absent".into())),
                )
            };
            if let Err(error) = container_cleanup {
                skipped.push(SkippedWorkspace {
                    path: persisted_path.clone(),
                    reason: "container_cleanup_failed".to_string(),
                    detail: format!("workspace preserved because container cleanup could not be verified: {error}"),
                });
                continue;
            }

            let observed_worktree_id = observe_checkout(&dir_path).worktree_id;

            // Attempt to remove git worktree if registered
            if matching_wt.is_some() {
                let mut args = vec!["worktree", "remove"];
                if force {
                    args.push("--force");
                }
                args.push(dir_path.to_str().unwrap_or("."));

                let remove_output = Command::new("git")
                    .args(["-C", main_repo.to_str().unwrap_or(".")])
                    .args(&args)
                    .bounded_output(CONTROL_TIMEOUT);
                match remove_output {
                    Ok(output) if output.status.success() => {}
                    Ok(output) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.clone(),
                            reason: "git_remove_failed".to_string(),
                            detail: format!(
                                "git refused worktree removal: {}; no files were deleted",
                                String::from_utf8_lossy(&output.stderr).trim()
                            ),
                        });
                        continue;
                    }
                    Err(error) => {
                        skipped.push(SkippedWorkspace {
                            path: persisted_path.clone(),
                            reason: "git_remove_failed".to_string(),
                            detail: format!(
                                "could not invoke git for worktree removal: {error}; no files were deleted"
                            ),
                        });
                        continue;
                    }
                }
            }

            if std::env::var_os("DECAPOD_VALIDATE_SKIP_CONTAINER_CLEANUP").is_none()
                && container_runtime::container_runtime_available()
            {
                let _ = container_runtime::remove_workspace_images_for_path(&dir_path);
            }

            if dir_path.exists()
                && let Some(owned) = ownership.as_ref()
            {
                owned.verify()?;
            }
            // Fallback: forcefully remove from disk if it still exists
            if let Err(error) = std::fs::remove_dir_all(&dir_path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                skipped.push(SkippedWorkspace {
                    path: persisted_path,
                    reason: "workspace_remove_failed".into(),
                    detail: format!("workspace cleanup incomplete: {error}"),
                });
                continue;
            }

            if !observed_worktree_id.is_empty() {
                let _ = todo::release_authoring_binding(
                    &main_repo.join(".decapod/data"),
                    &observed_worktree_id,
                    &crate::current_agent_id(),
                    "workspace.prune",
                );
            }

            pruned.push(PrunedWorkspace {
                path: persisted_path,
                reason: prune_reason,
            });
        }
    }

    // Report externally provisioned worktrees outside `.decapod/workspaces/`
    // as explicitly preserved (`reason: "externally_owned"`), never deleting them.
    if !external_worktree_ids.is_empty() {
        let normalized_main = normalize_path_for_compare(&canonical_main);
        let mut external_paths: Vec<String> = worktrees
            .keys()
            .filter(|wt_path| *wt_path != &normalized_main && !visited_paths.contains(*wt_path))
            .cloned()
            .collect();
        external_paths.sort();
        for wt_path_str in external_paths {
            let wt_path = PathBuf::from(&wt_path_str);
            if !wt_path.is_dir() {
                continue;
            }
            let candidate_id = observe_checkout(&wt_path).worktree_id;
            if !candidate_id.is_empty() && external_worktree_ids.contains(&candidate_id) {
                skipped.push(SkippedWorkspace {
                    path: path_policy::normalize_persisted_path(repo_root, &wt_path_str),
                    reason: "externally_owned".to_string(),
                    detail: "workspace is externally provisioned; Decapod never deletes externally owned worktrees, branches, or uncommitted files. Run `decapod workspace detach` to release custody binding only.".to_string(),
                });
            }
        }
    }

    // Call prune_stale_worktree_config to scrub .git/config entries
    let _ = prune_stale_worktree_config(repo_root);

    Ok(WorkspacePruneReport { pruned, skipped })
}

#[allow(dead_code)]
fn reconcile_workspace_containers(
    workspace: &Path,
    runtime: Result<String, DecapodError>,
) -> Result<(), DecapodError> {
    let _ = runtime;
    if workspace
        .join(container::MANAGED_DOCKERFILE_REL_PATH)
        .exists()
    {
        return Err(DecapodError::ValidationError(
            "Container runtime provenance is unknown; preserve the workspace and recover its owning engine explicitly.".into(),
        ));
    }
    // Legacy plain Git workspaces did not expose a managed container profile.
    Ok(())
}

// `all` recursively enumerates every untracked file. A validation pass only
// needs to know whether any untracked directory exists, so keep this check
// bounded by Git's collapsed directory-level status representation.
const WORKTREE_DIRTY_STATUS_ARGS: &[&str] = &[
    "status",
    "--porcelain=1",
    "--untracked-files=normal",
    "--ignore-submodules=none",
];

pub(crate) fn worktree_is_dirty(path: &Path) -> Result<bool, DecapodError> {
    worktree_is_dirty_with_timeout(path, CONTROL_TIMEOUT)
}

pub(crate) fn worktree_is_dirty_with_timeout(
    path: &Path,
    timeout: std::time::Duration,
) -> Result<bool, DecapodError> {
    let output = Command::new("git")
        .args(["-C", path.to_str().unwrap_or(".")])
        .args(WORKTREE_DIRTY_STATUS_ARGS)
        .bounded_output(timeout)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "git status failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(!output.stdout.is_empty())
}

fn workspace_image_tag(agent_id: &str, branch: &str) -> String {
    format!(
        "{}:{}-{}",
        container_runtime::DECAPOD_WORKSPACE_IMAGE_REPOSITORY,
        sanitize_agent_id(agent_id),
        branch.replace('/', "-")
    )
}
#[cfg(test)]
#[path = "../../../tests/unit/core/workspace_tests.rs"]
mod tests;
