//! Workspace capacity budgets, committed-base disk headroom, N-agent admission
//! forecasting, and safe isolation mode selection (#2035, preserving PR #2161).
//!
//! Reads `[workspace]` capacity policy from the exact committed base selected for
//! the new workspace (`{base_commit}:.decapod/config.toml`) so candidate edits
//! cannot silently relax or weaken accepted host budgets.
//!
//! When pressure requires it, invokes bounded #2034 GC (`workspace_gc::reconcile_bounded`)
//! once before denying admission with structured `WORKSPACE_CAPACITY_EXCEEDED` or
//! `WORKSPACE_DISK_SPACE_LOW` diagnostics carrying `reclaimable_bytes`, `live_bytes`,
//! and `uncertain_bytes`.

use crate::cli::{DecapodProjectConfig, WorkspaceConfigSection};
use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::entrypoint_integrity::history_git;
use crate::core::error::DecapodError;
use crate::core::workspace_gc;
use crate::core::workspace_ledger::{self, IsolationMode, ManagedResourceState};
use crate::core::workspace_prune_merged;
use crate::core::workspace_storage::{self, FilesystemStats};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

pub const CAPACITY_OVERRIDE_ENV: &str = "DECAPOD_CAPACITY_OVERRIDE_AUTHORITY";

const GIB: u64 = 1024 * 1024 * 1024;

fn default_host_reserve(total_bytes: u64) -> u64 {
    (total_bytes / 20).clamp(GIB / 2, 32 * GIB)
}

/// Bounded default host reserve for remote-only source-CI `decapod validate`
/// invocations where zero local proof commands, repository-contract suites, or
/// Rust worker volumes execute on the workstation (#2946).
fn default_remote_validate_reserve(total_bytes: u64) -> u64 {
    (total_bytes / 100).clamp(GIB / 2, 4 * GIB)
}

/// A point-in-time observation of the locally resolved base. Admission rechecks
/// the exact selected commit and the destination filesystem after any fetch.
#[derive(Serialize)]
pub(crate) struct DiskFloor {
    pub base_commit: String,
    pub min_free_bytes: u64,
    pub available_bytes: u64,
    pub source: String,
}

pub(crate) fn preview_disk_floor(repo: &Path) -> Option<DiskFloor> {
    let branch = crate::core::workspace::resolve_base_branch(repo, None);
    let reference = crate::core::workspace::base_ref_for_branch(repo, &branch)?;
    let resolved = history_git(
        repo,
        &["rev-parse", "--verify", &format!("{reference}^{{commit}}")],
    )?;
    if !resolved.status.success() {
        return None;
    }
    let base_commit = String::from_utf8(resolved.stdout).ok()?.trim().to_owned();
    let policy = load_committed_workspace_policy(repo, &base_commit).ok()?;
    let parent = repo.join(".decapod/workspaces");
    if parent.is_symlink() || repo.join(".decapod").is_symlink() {
        return None;
    }
    let path = parent.ancestors().find(|path| path.is_dir())?;
    Some(DiskFloor {
        base_commit,
        min_free_bytes: effective_disk_floor(&policy, path).ok()?,
        available_bytes: fs2::available_space(path).ok()?,
        source: if policy.min_free_bytes.is_some() {
            "committed"
        } else {
            "default"
        }
        .into(),
    })
}

/// Explicit outcome of the bounded GC pass attempted during capacity admission (#2319).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionGcOutcome {
    /// Bounded GC was not invoked (pressure did not require GC, or Cloud cutover skipped Local GC).
    #[default]
    NotInvoked,
    /// Bounded GC skipped work because debounce was active.
    Debounced,
    /// Bounded GC hit its wall-clock or candidate budget before evaluating all candidates.
    BudgetExhausted,
    /// Bounded GC completed within budget and found no eligible reclaimable workspaces/scratch.
    NoEligibleWork,
    /// Bounded GC reclaimed one or more resources and completed within budget.
    Reclaimed,
    /// Bounded GC returned an error instead of completing normally.
    Error,
}

impl AdmissionGcOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotInvoked => "not_invoked",
            Self::Debounced => "debounced",
            Self::BudgetExhausted => "budget_exhausted",
            Self::NoEligibleWork => "no_eligible_work",
            Self::Reclaimed => "reclaimed",
            Self::Error => "error",
        }
    }
}

/// Actionable retry guidance when capacity admission refuses a new workspace (#2319).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionRetryDisposition {
    /// Bounded GC exhausted its deadline/candidate budget; retrying admission or running `decapod workspace prune` can reclaim remaining eligible work.
    RetryAfterGcBudgetExhausted,
    /// Bounded GC failed (e.g. transient lock/storage error); inspect `gc_error` and retry once the underlying condition clears.
    RetryAfterGcError,
    /// Bounded GC was debounced; retry admission or run explicit `decapod workspace prune`.
    RetryAfterGcDebounced,
    /// Bounded GC reclaimed some resources while additional reclaimable bytes remain; retrying admission or pruning can recover.
    RetryAfterPartialReclamation,
    /// Bounded GC completed within budget with no remaining eligible work; admission stays refused until live work is merged/completed/removed or capacity limits change.
    #[default]
    ManualActionRequired,
    /// Local GC was skipped on a Cloud cutover; reconcile workspace capacity on the accepted checkout before retrying.
    ReconcileAcceptedCheckout,
}

impl AdmissionRetryDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RetryAfterGcBudgetExhausted => "retry_after_gc_budget_exhausted",
            Self::RetryAfterGcError => "retry_after_gc_error",
            Self::RetryAfterGcDebounced => "retry_after_gc_debounced",
            Self::RetryAfterPartialReclamation => "retry_after_partial_reclamation",
            Self::ManualActionRequired => "manual_action_required",
            Self::ReconcileAcceptedCheckout => "reconcile_accepted_checkout",
        }
    }

    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::RetryAfterGcBudgetExhausted
                | Self::RetryAfterGcError
                | Self::RetryAfterGcDebounced
                | Self::RetryAfterPartialReclamation
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdmissionDiagnostics {
    pub code: String,
    pub isolation_mode: IsolationMode,
    pub available_bytes: u64,
    pub forecast_bytes: u64,
    pub min_free_bytes: Option<u64>,
    pub soft_free_bytes: Option<u64>,
    pub repo_physical_bytes: u64,
    pub repo_budget_bytes: Option<u64>,
    pub workstream_physical_bytes: u64,
    pub workstream_budget_bytes: Option<u64>,
    pub active_workspaces: usize,
    pub max_concurrent_workspaces: Option<usize>,
    pub reclaimable_bytes: u64,
    pub live_bytes: u64,
    pub uncertain_bytes: u64,
    pub gc_invoked: bool,
    pub gc_reclaimed_bytes: u64,
    #[serde(default)]
    pub gc_outcome: AdmissionGcOutcome,
    #[serde(default)]
    pub gc_budget_exhausted: bool,
    #[serde(default)]
    pub gc_evaluated_candidates: usize,
    #[serde(default)]
    pub gc_remaining_candidates: usize,
    #[serde(default)]
    pub gc_elapsed_ms: u64,
    #[serde(default)]
    pub gc_reclaimed_count: usize,
    #[serde(default)]
    pub gc_skipped_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gc_skipped_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gc_error: Option<String>,
    #[serde(default)]
    pub retry_disposition: AdmissionRetryDisposition,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub retry_guidance: String,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub eligible_merged_worktrees: usize,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub eligible_merged_reclaimable_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prune_merged_hint: Option<String>,
    pub override_authority_required: Option<String>,
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn inspect_eligible_merged_hint(repo: &Path) -> (usize, u64, Option<String>) {
    let Ok(report) = workspace_prune_merged::inspect_merged_workspaces(repo) else {
        return (0, 0, None);
    };
    if report.eligible_count == 0 {
        return (0, 0, None);
    }
    let hint = format!(
        "{} clean merged local worktree(s) (~{} bytes) can be reclaimed safely; run `decapod workspace prune-merged --dry-run` to inspect and `decapod workspace prune-merged` to remove them.",
        report.eligible_count, report.reclaimable_bytes
    );
    (report.eligible_count, report.reclaimable_bytes, Some(hint))
}

#[derive(Debug, Clone)]
pub struct AdmissionDecision {
    pub isolation_mode: IsolationMode,
    pub gc_invoked: bool,
    pub gc_reclaimed_bytes: u64,
    pub gc_outcome: AdmissionGcOutcome,
    pub gc_budget_exhausted: bool,
    pub gc_elapsed_ms: u64,
    pub forecast_bytes: u64,
    pub policy: WorkspaceConfigSection,
}

/// Load `.decapod/config.toml` strictly from the exact committed base commit
/// (preserving PR #2161's committed-base authority boundary).
fn load_committed_project_config(
    repo: &Path,
    base_commit: &str,
) -> Result<Option<DecapodProjectConfig>, DecapodError> {
    let unavailable = || {
        DecapodError::ValidationError(
            "WORKSPACE_DISK_POLICY_UNAVAILABLE: could not read the committed worktree disk floor"
                .into(),
        )
    };
    let declaration = format!("{base_commit}:.decapod/config.toml");
    let config_bytes = match history_git(repo, &["show", &declaration]) {
        Some(output) if output.status.success() => output.stdout,
        _ => {
            let entry = history_git(
                repo,
                &["ls-tree", base_commit, "--", ".decapod/config.toml"],
            )
            .filter(|output| output.status.success())
            .ok_or_else(unavailable)?;
            if entry.stdout.is_empty() {
                return Ok(None);
            }
            return Err(unavailable());
        }
    };
    let config: DecapodProjectConfig =
        toml::from_str(std::str::from_utf8(&config_bytes).map_err(|_| unavailable())?)
            .map_err(|_| unavailable())?;
    Ok(Some(config))
}

/// Load `[workspace]` policy strictly from the exact committed base commit
/// (preserving PR #2161's committed-base authority boundary).
pub fn load_committed_workspace_policy(
    repo: &Path,
    base_commit: &str,
) -> Result<WorkspaceConfigSection, DecapodError> {
    Ok(load_committed_project_config(repo, base_commit)?
        .map(|config| config.workspace)
        .unwrap_or_default())
}

pub(crate) fn effective_disk_floor(
    policy: &WorkspaceConfigSection,
    path: &Path,
) -> std::io::Result<u64> {
    effective_validate_disk_floor(policy, path, false)
}

fn effective_validate_disk_floor(
    policy: &WorkspaceConfigSection,
    path: &Path,
    remote_only_validation: bool,
) -> std::io::Result<u64> {
    if let Some(required) = policy.min_free_bytes {
        return Ok(required);
    }
    let reserve = if remote_only_validation {
        default_remote_validate_reserve
    } else {
        default_host_reserve
    };
    fs2::total_space(path).map(reserve).map_err(|error| {
        std::io::Error::other(format!(
            "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not measure total bytes at {}: {error}",
            path.display()
        ))
    })
}

/// Preserved PR #2161 disk-headroom guard for committed-base `workspace.min_free_bytes`.
pub fn require_worktree_disk_headroom(
    repo: &Path,
    workspace_parent: &Path,
    base_commit: &str,
) -> Result<(), DecapodError> {
    let policy = load_committed_workspace_policy(repo, base_commit)?;
    check_min_free_floor(repo, &policy, workspace_parent, None)
}

#[cfg_attr(not(test), allow(dead_code))]
fn evaluate_validate_disk_headroom(
    main_repo: &Path,
    policy: &WorkspaceConfigSection,
    base_floor: u64,
    headroom_margin: u64,
    available: u64,
) -> Result<(), DecapodError> {
    evaluate_validate_disk_headroom_with_mode(
        main_repo,
        policy,
        false,
        base_floor,
        headroom_margin,
        available,
    )
}

fn evaluate_validate_disk_headroom_with_mode(
    main_repo: &Path,
    policy: &WorkspaceConfigSection,
    remote_only_validation: bool,
    base_floor: u64,
    headroom_margin: u64,
    available: u64,
) -> Result<(), DecapodError> {
    if base_floor == 0 {
        return Ok(());
    }
    let required = base_floor.saturating_add(headroom_margin);
    if available >= required {
        return Ok(());
    }
    let floor_label = if policy.min_free_bytes.is_some() {
        "committed workspace.min_free_bytes"
    } else if remote_only_validation {
        "default remote-preflight host reserve"
    } else {
        "default host reserve"
    };
    let margin_note = if headroom_margin > 0 {
        format!(" (base {base_floor} + validate_headroom_bytes {headroom_margin})")
    } else {
        String::new()
    };
    let (eligible_count, eligible_bytes, hint) = inspect_eligible_merged_hint(main_repo);
    let reclaim_guidance = if let Some(h) = hint {
        format!(
            "; eligible_merged_worktrees={eligible_count}; eligible_merged_reclaimable_bytes={eligible_bytes}; hint={h}"
        )
    } else {
        "; hint=Free disk space or reclaim merged workspaces with `decapod workspace prune-merged --dry-run` / `decapod workspace prune-merged` (inspect budgets with `decapod workspace storage --json`) before rerunning `decapod validate`.".to_string()
    };
    Err(DecapodError::ValidationError(format!(
        "WORKSPACE_DISK_SPACE_LOW: local worktree filesystem has {available} available bytes; the {floor_label} requires {required}{margin_note} before launching validation suites{reclaim_guidance}"
    )))
}

/// Fast (<50ms) startup disk-headroom preflight invoked at the start of `decapod validate`
/// before spawning multi-minute proof suites (#2869). Reads `[workspace]` and `[proof]`
/// policy strictly from `base_commit` so candidate edits can never lower or weaken the
/// committed reserve or misclassify a local-proof repo as remote-only (#2946), optionally
/// adding `workspace.validate_headroom_bytes`, and surfaces `#2845`
/// `decapod workspace prune-merged` reclaim hints on denial.
pub(crate) fn require_validate_disk_headroom(
    repo_root: &Path,
    base_commit: &str,
) -> Result<(), DecapodError> {
    let main_repo = crate::core::workspace::get_main_repo_root(repo_root)
        .unwrap_or_else(|_| repo_root.to_path_buf());
    let committed_config = load_committed_project_config(&main_repo, base_commit)?;
    let policy = committed_config
        .as_ref()
        .map(|config| config.workspace.clone())
        .unwrap_or_default();
    if policy.min_free_bytes == Some(0) {
        return Ok(());
    }
    let remote_only_validation = committed_config
        .as_ref()
        .is_some_and(|config| config.proof.uses_remote_only_validation());
    let parent = main_repo.join(".decapod/workspaces");
    if parent.is_symlink() || main_repo.join(".decapod").is_symlink() {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_DISK_SPACE_UNAVAILABLE: refusing symlinked .decapod workspace path".into(),
        ));
    }
    let check_path = parent
        .ancestors()
        .find(|p| p.is_dir())
        .unwrap_or(main_repo.as_path());
    let base_floor = effective_validate_disk_floor(&policy, check_path, remote_only_validation)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    if base_floor == 0 {
        return Ok(());
    }
    let headroom_margin = policy.validate_headroom_bytes.unwrap_or(0);
    let available = fs2::available_space(check_path).map_err(|error| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not measure available bytes on the worktree filesystem: {error}"
        ))
    })?;
    evaluate_validate_disk_headroom_with_mode(
        &main_repo,
        &policy,
        remote_only_validation,
        base_floor,
        headroom_margin,
        available,
    )
}

fn check_min_free_floor(
    repo: &Path,
    policy: &WorkspaceConfigSection,
    workspace_parent: &Path,
    diag_context: Option<&AdmissionDiagnostics>,
) -> Result<(), DecapodError> {
    let Some(required) = policy.min_free_bytes.filter(|&bytes| bytes > 0) else {
        return Ok(());
    };
    let available = fs2::available_space(workspace_parent).map_err(|error| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not measure available bytes on the worktree filesystem: {error}"
        ))
    })?;
    if available < required {
        let (eligible_count, eligible_bytes, hint) = inspect_eligible_merged_hint(repo);
        let hint_suffix = hint
            .as_ref()
            .map(|h| format!("; eligible_merged_worktrees={eligible_count}; hint={h}"))
            .unwrap_or_default();
        if let Some(diag) = diag_context {
            let mut d = diag.clone();
            if eligible_count > 0 {
                d.eligible_merged_worktrees = eligible_count;
                d.eligible_merged_reclaimable_bytes = eligible_bytes;
                d.prune_merged_hint = hint;
            }
            let diag_json = serde_json::to_string(&d).unwrap_or_default();
            return Err(DecapodError::ValidationError(format!(
                "WORKSPACE_DISK_SPACE_LOW: local worktree filesystem has {available} available bytes; the committed workspace.min_free_bytes requires {required}{hint_suffix} | diagnostics={diag_json}"
            )));
        }
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_DISK_SPACE_LOW: local worktree filesystem has {available} available bytes; the committed workspace.min_free_bytes requires {required}{hint_suffix}"
        )));
    }
    Ok(())
}

/// Choose a safe isolation mode from committed policy, target context (host vs container),
/// and filesystem COW capabilities. NEVER uses mutable hardlink aliasing.
pub fn select_isolation_mode(
    policy: &WorkspaceConfigSection,
    for_container: bool,
    fs_stats: Option<&FilesystemStats>,
) -> IsolationMode {
    match policy.isolation_mode.unwrap_or(IsolationMode::Auto) {
        IsolationMode::Auto => {
            if for_container {
                if fs_stats.is_some_and(|fs| fs.cow_clone_capable) {
                    IsolationMode::ReflinkClone
                } else {
                    IsolationMode::StandaloneClone
                }
            } else {
                IsolationMode::LinkedWorktree
            }
        }
        IsolationMode::ReflinkClone => {
            if fs_stats.is_some_and(|fs| fs.cow_clone_capable) {
                IsolationMode::ReflinkClone
            } else if for_container {
                IsolationMode::StandaloneClone
            } else {
                IsolationMode::LinkedWorktree
            }
        }
        explicit => explicit,
    }
}

/// Admit a new workspace allocation (linked worktree OR standalone/reflink container clone)
/// against committed-base disk floor, soft threshold, repo/workstream byte budgets, and
/// N-agent concurrency limits.
///
/// Invokes bounded #2034 GC ONCE when pressure requires it before denying admission.
pub fn admit_new_workspace(
    repo: &Path,
    workspace_parent: &Path,
    base_commit: &str,
    for_container: bool,
    workstream_id: Option<&str>,
) -> Result<AdmissionDecision, DecapodError> {
    admit_new_workspace_with_gc(
        repo,
        workspace_parent,
        base_commit,
        for_container,
        workstream_id,
        |target_repo| workspace_gc::reconcile_bounded(target_repo, "capacity.admission", true),
    )
}

/// Admit a new workspace allocation using a caller-supplied bounded GC executor (#2319).
/// Preserves all committed capacity limits while allowing deterministic instrumentation
/// and testing of GC budget exhaustion, GC errors, and non-eligible refusals.
pub fn admit_new_workspace_with_gc<F>(
    repo: &Path,
    workspace_parent: &Path,
    base_commit: &str,
    for_container: bool,
    workstream_id: Option<&str>,
    gc_runner: F,
) -> Result<AdmissionDecision, DecapodError>
where
    F: FnOnce(&Path) -> Result<workspace_gc::GcReport, DecapodError>,
{
    let mut policy = load_committed_workspace_policy(repo, base_commit)?;
    let fs_stats = workspace_storage::inspect_filesystem(workspace_parent).ok();
    let isolation_mode = select_isolation_mode(&policy, for_container, fs_stats.as_ref());
    let default_reserve = policy.min_free_bytes.is_none();
    if default_reserve {
        let total_bytes = match fs_stats.as_ref() {
            Some(stats) => stats.total_bytes,
            None => fs2::total_space(workspace_parent).map_err(|error| {
                DecapodError::ValidationError(format!(
                    "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not establish the default host reserve: {error}"
                ))
            })?,
        };
        policy.min_free_bytes = Some(default_host_reserve(total_bytes));
    }

    // A committed zero floor keeps its existing meaning. Every other default
    // or committed floor comes from the volume that will hold this checkout.
    let has_any_budget = policy.min_free_bytes.is_some_and(|v| v > 0)
        || policy.soft_free_bytes.is_some_and(|v| v > 0)
        || policy.repo_budget_bytes.is_some_and(|v| v > 0)
        || policy.workstream_budget_bytes.is_some_and(|v| v > 0)
        || policy.max_concurrent_workspaces.is_some_and(|v| v > 0);
    if !has_any_budget {
        return Ok(AdmissionDecision {
            isolation_mode,
            gc_invoked: false,
            gc_reclaimed_bytes: 0,
            gc_outcome: AdmissionGcOutcome::NotInvoked,
            gc_budget_exhausted: false,
            gc_elapsed_ms: 0,
            forecast_bytes: 0,
            policy,
        });
    }

    // Measure available disk space up front (preserving WORKSPACE_DISK_SPACE_UNAVAILABLE).
    let mut available_bytes = fs2::available_space(workspace_parent).map_err(|error| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not measure available bytes on the worktree filesystem: {error}"
        ))
    })?;

    // If ONLY min_free_bytes is configured and we already have plenty of space, avoid full storage walk!
    let only_min_free = policy.soft_free_bytes.unwrap_or(0) == 0
        && policy.repo_budget_bytes.unwrap_or(0) == 0
        && policy.workstream_budget_bytes.unwrap_or(0) == 0
        && policy.max_concurrent_workspaces.unwrap_or(0) == 0;
    if only_min_free
        && policy
            .min_free_bytes
            .is_none_or(|req| req == 0 || available_bytes >= req)
    {
        return Ok(AdmissionDecision {
            isolation_mode,
            gc_invoked: false,
            gc_reclaimed_bytes: 0,
            gc_outcome: AdmissionGcOutcome::NotInvoked,
            gc_budget_exhausted: false,
            gc_elapsed_ms: 0,
            forecast_bytes: 0,
            policy,
        });
    }

    let accepted_repo = crate::core::workspace::get_main_repo_root(repo)?;
    let cloud_cutover = !crate::core::workspace_lifecycle::is_cloud_workspace_root(&accepted_repo)
        && crate::core::cloud_workspace::committed_ref_is_cloud_project(repo, base_commit);
    let mut storage = workspace_storage::measure_repo_storage_for_backend(repo, cloud_cutover)?;
    let forecast_bytes = forecast_workspace_bytes(&storage, isolation_mode);
    let mut active_workspaces = count_active_workspaces(repo, &storage);
    let mut workstream_bytes =
        measure_workstream_bytes(repo, workstream_id, &storage, cloud_cutover)?;

    let needs_gc = pressure_exceeds_policy(
        &policy,
        available_bytes,
        forecast_bytes,
        storage.totals.physical_bytes,
        workstream_bytes,
        active_workspaces,
    );

    let mut gc_invoked = false;
    let mut gc_reclaimed_bytes = 0u64;
    let mut gc_outcome = AdmissionGcOutcome::NotInvoked;
    let mut gc_budget_exhausted = false;
    let mut gc_evaluated_candidates = 0usize;
    let mut gc_remaining_candidates = 0usize;
    let mut gc_elapsed_ms = 0u64;
    let mut gc_reclaimed_count = 0usize;
    let mut gc_skipped_count = 0usize;
    let mut gc_skipped_reasons: Vec<String> = Vec::new();
    let mut gc_error: Option<String> = None;

    // The accepted checkout owns reclamation. A Cloud cutover still measures
    // host capacity and denies over-budget allocation without running Local GC.
    if needs_gc && !cloud_cutover {
        gc_invoked = true;
        match gc_runner(repo) {
            Ok(gc_report) => {
                gc_reclaimed_bytes = gc_report.physical_bytes_reclaimed;
                gc_budget_exhausted = gc_report.budget_exhausted;
                gc_evaluated_candidates = gc_report.evaluated_candidates;
                gc_remaining_candidates = gc_report.remaining_candidates;
                gc_elapsed_ms = gc_report.elapsed_ms;
                gc_reclaimed_count = gc_report.reclaimed.len();
                gc_skipped_count = gc_report.skipped.len();
                let mut reasons: std::collections::BTreeSet<String> =
                    std::collections::BTreeSet::new();
                for skipped in &gc_report.skipped {
                    let trimmed = skipped.reason.trim();
                    if !trimmed.is_empty() {
                        reasons.insert(trimmed.to_string());
                    }
                }
                gc_skipped_reasons = reasons.into_iter().take(16).collect();
                gc_outcome = classify_gc_report_outcome(&gc_report);
            }
            Err(error) => {
                gc_outcome = AdmissionGcOutcome::Error;
                gc_error = Some(error.to_string());
            }
        }
        // Re-measure after bounded GC pass
        available_bytes = fs2::available_space(workspace_parent).map_err(|error| {
            DecapodError::ValidationError(format!(
                "WORKSPACE_DISK_SPACE_UNAVAILABLE: could not measure available bytes on the worktree filesystem: {error}"
            ))
        })?;
        storage = workspace_storage::measure_repo_storage(repo)?;
        active_workspaces = count_active_workspaces(repo, &storage);
        workstream_bytes = measure_workstream_bytes(repo, workstream_id, &storage, cloud_cutover)?;
    }

    let (retry_disposition, retry_guidance) = classify_retry_disposition(
        cloud_cutover,
        gc_outcome,
        gc_elapsed_ms,
        gc_evaluated_candidates,
        gc_remaining_candidates,
        gc_reclaimed_count,
        gc_skipped_count,
        &gc_skipped_reasons,
        storage.totals.reclaimable_bytes,
    );

    let diag = AdmissionDiagnostics {
        code: String::new(),
        isolation_mode,
        available_bytes,
        forecast_bytes,
        min_free_bytes: policy.min_free_bytes,
        soft_free_bytes: policy.soft_free_bytes,
        repo_physical_bytes: storage.totals.physical_bytes,
        repo_budget_bytes: policy.repo_budget_bytes,
        workstream_physical_bytes: workstream_bytes,
        workstream_budget_bytes: policy.workstream_budget_bytes,
        active_workspaces,
        max_concurrent_workspaces: policy.max_concurrent_workspaces,
        reclaimable_bytes: storage.totals.reclaimable_bytes,
        live_bytes: storage.totals.live_bytes,
        uncertain_bytes: storage.totals.uncertain_bytes,
        gc_invoked,
        gc_reclaimed_bytes,
        gc_outcome,
        gc_budget_exhausted,
        gc_evaluated_candidates,
        gc_remaining_candidates,
        gc_elapsed_ms,
        gc_reclaimed_count,
        gc_skipped_count,
        gc_skipped_reasons,
        gc_error,
        retry_disposition,
        retry_guidance,
        eligible_merged_worktrees: 0,
        eligible_merged_reclaimable_bytes: 0,
        prune_merged_hint: None,
        override_authority_required: policy.override_authority.clone(),
    };

    // 1. Hard disk floor (WORKSPACE_DISK_SPACE_LOW), preserved from PR #2161.
    if let Some(required) = policy.min_free_bytes.filter(|&b| b > 0)
        && available_bytes < required
    {
        let mut d = diag;
        d.code = "WORKSPACE_DISK_SPACE_LOW".to_string();
        let (eligible_count, eligible_bytes, hint) = inspect_eligible_merged_hint(repo);
        if eligible_count > 0 {
            d.eligible_merged_worktrees = eligible_count;
            d.eligible_merged_reclaimable_bytes = eligible_bytes;
            d.prune_merged_hint = hint.clone();
        }
        let hint_suffix = hint
            .as_ref()
            .map(|h| format!(" eligible_merged_worktrees={eligible_count} hint=\"{h}\""))
            .unwrap_or_default();
        let authority = if default_reserve {
            "the default host reserve"
        } else {
            "the committed workspace.min_free_bytes"
        };
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_DISK_SPACE_LOW: local worktree filesystem has {available_bytes} available bytes; {authority} requires {required}; gc_outcome={} gc_budget_exhausted={} gc_remaining_candidates={} retry_disposition={}{hint_suffix} | diagnostics={}",
            d.gc_outcome.as_str(),
            d.gc_budget_exhausted,
            d.gc_remaining_candidates,
            d.retry_disposition.as_str(),
            serde_json::to_string(&d).unwrap_or_default()
        )));
    }

    let has_valid_override = explicit_override_granted(&policy);

    // 2. Repository physical byte budget
    if let Some(budget) = policy.repo_budget_bytes.filter(|&b| b > 0)
        && storage.totals.physical_bytes.saturating_add(forecast_bytes) > budget
        && !has_valid_override
    {
        let mut d = diag;
        d.code = "WORKSPACE_CAPACITY_EXCEEDED".to_string();
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_CAPACITY_EXCEEDED: projected repository physical bytes ({} + {forecast_bytes}) exceed committed workspace.repo_budget_bytes ({budget}); live_bytes={} reclaimable_bytes={} uncertain_bytes={} gc_outcome={} gc_budget_exhausted={} gc_remaining_candidates={} retry_disposition={} | diagnostics={}",
            storage.totals.physical_bytes,
            storage.totals.live_bytes,
            storage.totals.reclaimable_bytes,
            storage.totals.uncertain_bytes,
            d.gc_outcome.as_str(),
            d.gc_budget_exhausted,
            d.gc_remaining_candidates,
            d.retry_disposition.as_str(),
            serde_json::to_string(&d).unwrap_or_default()
        )));
    }

    // 3. Workstream physical byte budget
    if let Some(budget) = policy.workstream_budget_bytes.filter(|&b| b > 0)
        && workstream_bytes.saturating_add(forecast_bytes) > budget
        && !has_valid_override
    {
        let mut d = diag;
        d.code = "WORKSPACE_CAPACITY_EXCEEDED".to_string();
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_CAPACITY_EXCEEDED: projected workstream physical bytes ({workstream_bytes} + {forecast_bytes}) exceed committed workspace.workstream_budget_bytes ({budget}); live_bytes={} reclaimable_bytes={} uncertain_bytes={} gc_outcome={} gc_budget_exhausted={} gc_remaining_candidates={} retry_disposition={} | diagnostics={}",
            storage.totals.live_bytes,
            storage.totals.reclaimable_bytes,
            storage.totals.uncertain_bytes,
            d.gc_outcome.as_str(),
            d.gc_budget_exhausted,
            d.gc_remaining_candidates,
            d.retry_disposition.as_str(),
            serde_json::to_string(&d).unwrap_or_default()
        )));
    }

    // 4. Max concurrent workspaces cap (N-agent admission)
    if let Some(max_ws) = policy.max_concurrent_workspaces.filter(|&n| n > 0)
        && active_workspaces >= max_ws
        && !has_valid_override
    {
        let mut d = diag;
        d.code = "WORKSPACE_CAPACITY_EXCEEDED".to_string();
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_CAPACITY_EXCEEDED: active managed workspaces ({active_workspaces}) reached committed workspace.max_concurrent_workspaces ({max_ws}); live_bytes={} reclaimable_bytes={} uncertain_bytes={} gc_outcome={} gc_budget_exhausted={} gc_remaining_candidates={} retry_disposition={} | diagnostics={}",
            storage.totals.live_bytes,
            storage.totals.reclaimable_bytes,
            storage.totals.uncertain_bytes,
            d.gc_outcome.as_str(),
            d.gc_budget_exhausted,
            d.gc_remaining_candidates,
            d.retry_disposition.as_str(),
            serde_json::to_string(&d).unwrap_or_default()
        )));
    }

    Ok(AdmissionDecision {
        isolation_mode,
        gc_invoked,
        gc_reclaimed_bytes,
        gc_outcome,
        gc_budget_exhausted,
        gc_elapsed_ms,
        forecast_bytes,
        policy,
    })
}

fn classify_gc_report_outcome(report: &workspace_gc::GcReport) -> AdmissionGcOutcome {
    if report.debounced {
        AdmissionGcOutcome::Debounced
    } else if report.budget_exhausted
        && (report.remaining_candidates > 0
            || (report.reclaimed.is_empty() && report.physical_bytes_reclaimed == 0))
    {
        AdmissionGcOutcome::BudgetExhausted
    } else if !report.reclaimed.is_empty() || report.physical_bytes_reclaimed > 0 {
        AdmissionGcOutcome::Reclaimed
    } else {
        AdmissionGcOutcome::NoEligibleWork
    }
}

#[allow(clippy::too_many_arguments)]
fn classify_retry_disposition(
    cloud_cutover: bool,
    gc_outcome: AdmissionGcOutcome,
    gc_elapsed_ms: u64,
    gc_evaluated_candidates: usize,
    gc_remaining_candidates: usize,
    gc_reclaimed_count: usize,
    gc_skipped_count: usize,
    gc_skipped_reasons: &[String],
    reclaimable_bytes: u64,
) -> (AdmissionRetryDisposition, String) {
    match gc_outcome {
        AdmissionGcOutcome::NotInvoked if cloud_cutover => (
            AdmissionRetryDisposition::ReconcileAcceptedCheckout,
            "Local bounded GC is skipped during Cloud cutover; reconcile or prune eligible workspaces on the accepted checkout and retry admission.".to_string(),
        ),
        AdmissionGcOutcome::NotInvoked => (
            AdmissionRetryDisposition::ManualActionRequired,
            "Bounded GC was not invoked; inspect workspace capacity budgets and active workspaces before retrying.".to_string(),
        ),
        AdmissionGcOutcome::Debounced => (
            AdmissionRetryDisposition::RetryAfterGcDebounced,
            "Bounded GC was debounced before reclaiming capacity; retry admission or run `decapod workspace prune`.".to_string(),
        ),
        AdmissionGcOutcome::BudgetExhausted => (
            AdmissionRetryDisposition::RetryAfterGcBudgetExhausted,
            format!(
                "Bounded GC exhausted its deadline/candidate budget after {gc_elapsed_ms}ms (evaluated={gc_evaluated_candidates}, remaining={gc_remaining_candidates}, reclaimed={gc_reclaimed_count}); retry admission or run `decapod workspace prune` to reclaim remaining eligible work."
            ),
        ),
        AdmissionGcOutcome::Error => (
            AdmissionRetryDisposition::RetryAfterGcError,
            "Bounded GC returned an error during admission; inspect `gc_error`, resolve the underlying lock or storage condition, and retry admission or run `decapod workspace prune`.".to_string(),
        ),
        AdmissionGcOutcome::Reclaimed if reclaimable_bytes > 0 => (
            AdmissionRetryDisposition::RetryAfterPartialReclamation,
            format!(
                "Bounded GC reclaimed {gc_reclaimed_count} resource(s) and {reclaimable_bytes} reclaimable bytes remain; retry admission or run `decapod workspace prune`."
            ),
        ),
        AdmissionGcOutcome::Reclaimed => (
            AdmissionRetryDisposition::ManualActionRequired,
            format!(
                "Bounded GC completed within budget and reclaimed {gc_reclaimed_count} resource(s), but committed capacity limits remain exceeded; merge/complete live workspaces or adjust committed capacity policy."
            ),
        ),
        AdmissionGcOutcome::NoEligibleWork => {
            let guidance = if gc_evaluated_candidates == 0 {
                    format!("Bounded GC evaluated no candidates ({gc_elapsed_ms}ms, skipped={gc_skipped_count}). Reclaimable capacity is unknown. Inspect workspace storage before retrying.")
                } else if gc_skipped_reasons.is_empty() {
                format!(
                    "Bounded GC completed within budget ({gc_elapsed_ms}ms, evaluated={gc_evaluated_candidates}, skipped={gc_skipped_count}) with no eligible reclaimable work; merge/complete live workspaces or adjust committed capacity policy."
                )
            } else {
                format!(
                    "Bounded GC completed within budget ({gc_elapsed_ms}ms, evaluated={gc_evaluated_candidates}, skipped={gc_skipped_count}, reasons={}) with no eligible reclaimable work; resolve preserved workspace blockers or adjust committed capacity policy.",
                    gc_skipped_reasons.join(",")
                )
            };
            (AdmissionRetryDisposition::ManualActionRequired, guidance)
        }
    }
}

fn pressure_exceeds_policy(
    policy: &WorkspaceConfigSection,
    available_bytes: u64,
    forecast_bytes: u64,
    repo_physical_bytes: u64,
    workstream_bytes: u64,
    active_workspaces: usize,
) -> bool {
    if policy
        .min_free_bytes
        .is_some_and(|req| req > 0 && available_bytes < req)
    {
        return true;
    }
    if policy
        .soft_free_bytes
        .is_some_and(|soft| soft > 0 && available_bytes.saturating_sub(forecast_bytes) < soft)
    {
        return true;
    }
    if policy
        .repo_budget_bytes
        .is_some_and(|b| b > 0 && repo_physical_bytes.saturating_add(forecast_bytes) > b)
    {
        return true;
    }
    if policy
        .workstream_budget_bytes
        .is_some_and(|b| b > 0 && workstream_bytes.saturating_add(forecast_bytes) > b)
    {
        return true;
    }
    if policy
        .max_concurrent_workspaces
        .is_some_and(|m| m > 0 && active_workspaces >= m)
    {
        return true;
    }
    false
}

fn forecast_workspace_bytes(
    storage: &workspace_storage::StorageReport,
    isolation_mode: IsolationMode,
) -> u64 {
    let tracked = storage.categories.tracked_checkout.physical_bytes;
    let packs = storage.categories.git_packs.physical_bytes;
    // Estimate canonical single checkout size from total tracked / (1 + workspace count)
    let checkout_divisor = (storage.workspaces.len() as u64).saturating_add(1);
    let per_checkout = tracked / checkout_divisor;
    match isolation_mode {
        IsolationMode::ReflinkClone => 64 * 1024, // COW metadata overhead
        IsolationMode::SparseWorktree => per_checkout / 4,
        IsolationMode::LinkedWorktree | IsolationMode::TrustedAlternates | IsolationMode::Auto => {
            per_checkout
        }
        IsolationMode::StandaloneClone => per_checkout.saturating_add(packs / checkout_divisor),
    }
}

fn count_active_workspaces(repo: &Path, storage: &workspace_storage::StorageReport) -> usize {
    let _ = repo;
    storage
        .workspaces
        .iter()
        .filter(|w| !matches!(w.state, ManagedResourceState::Reclaimed))
        .count()
}

fn measure_workstream_bytes(
    repo: &Path,
    workstream_id: Option<&str>,
    storage: &workspace_storage::StorageReport,
    cloud_mode: bool,
) -> Result<u64, DecapodError> {
    let Some(ws_id) = workstream_id.filter(|s| !s.trim().is_empty()) else {
        return Ok(0);
    };
    let records = workspace_ledger::list_resources_for_backend(repo, cloud_mode).map_err(|error| {
        DecapodError::ValidationError(format!(
            "WORKSPACE_LEDGER_UNAVAILABLE: cannot measure the active workstream's storage: {error}"
        ))
    })?;
    let matching_paths: std::collections::HashSet<String> = records
        .into_iter()
        .filter(|r| {
            r.state != ManagedResourceState::Reclaimed
                && r.owner.workstream_id.as_deref() == Some(ws_id)
        })
        .map(|r| {
            crate::core::path_policy::normalize_persisted_path(
                repo,
                &r.canonical_path.to_string_lossy(),
            )
        })
        .collect();
    Ok(storage
        .workspaces
        .iter()
        .filter(|w| matching_paths.contains(&w.path))
        .map(|w| w.physical_bytes)
        .sum())
}

fn explicit_override_granted(policy: &WorkspaceConfigSection) -> bool {
    let Some(expected) = policy
        .override_authority
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    std::env::var(CAPACITY_OVERRIDE_ENV)
        .ok()
        .is_some_and(|provided| provided.trim() == expected)
}

/// Attempt a COW reflink clone of `.git/objects` or a directory using APFS `clonefile`
/// (`cp -cR` on macOS) or Linux `cp --reflink=always -a`. Never falls back to hardlinks!
/// Returns `Ok(true)` if reflink copy succeeded, `Ok(false)` if unsupported on this filesystem.
pub fn try_reflink_copy_dir(src: &Path, dst: &Path) -> Result<bool, DecapodError> {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("cp")
            .args([
                "-cR",
                src.to_str().unwrap_or("."),
                dst.to_str().unwrap_or("."),
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if out.status.success() {
            return Ok(true);
        }
        let _ = std::fs::remove_dir_all(dst);
        Ok(false)
    }
    #[cfg(target_os = "linux")]
    {
        let out = Command::new("cp")
            .args([
                "--reflink=always",
                "-a",
                src.to_str().unwrap_or("."),
                dst.to_str().unwrap_or("."),
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(DecapodError::IoError)?;
        if out.status.success() {
            return Ok(true);
        }
        let _ = std::fs::remove_dir_all(dst);
        Ok(false)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (src, dst);
        Ok(false)
    }
}

/// Configure cone-mode sparse checkout on a linked worktree while ALWAYS preserving
/// `.decapod`, `.github`, and model manifest paths so CI/model materialization stays intact.
pub fn configure_sparse_worktree(
    worktree_path: &Path,
    extra_cones: &[&str],
) -> Result<(), DecapodError> {
    let init = Command::new("git")
        .args([
            "-C",
            worktree_path.to_str().unwrap_or("."),
            "sparse-checkout",
            "init",
            "--cone",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !init.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_SPARSE_CHECKOUT_FAILED: {}",
            String::from_utf8_lossy(&init.stderr).trim()
        )));
    }
    let mut cones: Vec<&str> = vec![".decapod", ".github", "models", "assets"];
    for extra in extra_cones {
        if !extra.trim().is_empty() && !cones.contains(extra) {
            cones.push(extra);
        }
    }
    let mut args = vec![
        "-C",
        worktree_path.to_str().unwrap_or("."),
        "sparse-checkout",
        "set",
    ];
    args.extend(cones);
    let set = Command::new("git")
        .args(&args)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !set.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "WORKSPACE_SPARSE_CHECKOUT_FAILED: {}",
            String::from_utf8_lossy(&set.stderr).trim()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod host_reserve_tests {
    use super::*;

    #[test]
    fn omitted_disk_floor_reserves_capacity_on_the_workspace_volume() {
        assert_eq!(default_host_reserve(4 * GIB), GIB / 2);
        assert_eq!(default_host_reserve(100 * GIB), 5 * GIB);
        assert_eq!(default_host_reserve(1024 * GIB), 32 * GIB);
    }

    #[test]
    fn capacity_pressure_uses_the_floor_and_does_not_infer_reclaimable_space() {
        let policy = WorkspaceConfigSection {
            min_free_bytes: Some(default_host_reserve(100 * GIB)),
            ..Default::default()
        };
        assert!(pressure_exceeds_policy(&policy, 4 * GIB, 1, 0, 0, 0));
        assert!(!pressure_exceeds_policy(&policy, 6 * GIB, 1, 0, 0, 0));
        let (_, guidance) = classify_retry_disposition(
            false,
            AdmissionGcOutcome::NoEligibleWork,
            0,
            0,
            0,
            0,
            0,
            &[],
            0,
        );
        assert!(guidance.contains("unknown"));
    }

    #[test]
    fn admission_requires_storage_evidence_when_disk_floor_is_omitted() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path();
        let git = |arguments: &[&str]| {
            let output = Command::new("git")
                .args(arguments)
                .current_dir(repo)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "--quiet", "--initial-branch=master"]);
        git(&[
            "-c",
            "user.name=Capacity Fixture",
            "-c",
            "user.email=capacity@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "unconfigured admission",
        ]);
        let missing = repo.join("unmeasurable");
        let error = admit_new_workspace(repo, &missing, "HEAD", false, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("WORKSPACE_DISK_SPACE_UNAVAILABLE"),
            "{error}"
        );

        let config = repo.join(".decapod/config.toml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(
            &config,
            r#"[repo]
backend = "local"
base_branch = "master"

[workspace]
min_free_bytes = 0
"#,
        )
        .unwrap();
        git(&["add", ".decapod/config.toml"]);
        git(&[
            "-c",
            "user.name=Capacity Fixture",
            "-c",
            "user.email=capacity@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--quiet",
            "-m",
            "commit an explicit disk floor",
        ]);
        let admission = admit_new_workspace(repo, &missing, "HEAD", false, None).unwrap();
        assert_eq!(admission.policy.min_free_bytes, Some(0));
    }

    #[test]
    fn disk_space_low_surfaces_eligible_merged_worktrees_and_prune_merged_hint() {
        let temp = tempfile::tempdir().unwrap();
        let origin = temp.path().join("origin.git");
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let run_git = |dir: &Path, args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&origin, &["init", "--bare", "--initial-branch=master"]);
        run_git(&repo, &["init", "--quiet", "--initial-branch=master"]);
        run_git(&repo, &["config", "user.name", "Capacity Fixture"]);
        run_git(&repo, &["config", "user.email", "capacity@example.invalid"]);
        run_git(&repo, &["config", "commit.gpgsign", "false"]);
        run_git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );

        let ws_parent = repo.join(".decapod/workspaces");
        std::fs::create_dir_all(&ws_parent).unwrap();
        let config = repo.join(".decapod/config.toml");
        // Set an impossibly large disk floor so WORKSPACE_DISK_SPACE_LOW triggers deterministically.
        std::fs::write(
            &config,
            format!(
                "[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[workspace]\nmin_free_bytes = {}\n",
                u64::MAX / 2
            ),
        )
        .unwrap();
        run_git(&repo, &["add", ".decapod/config.toml"]);
        run_git(
            &repo,
            &["commit", "--quiet", "-m", "commit huge disk floor"],
        );
        run_git(&repo, &["push", "--quiet", "-u", "origin", "master"]);

        // Create one clean merged local worktree under .decapod/workspaces/.
        let wt_merged = ws_parent.join("wt-clean-merged");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/clean-merged",
                wt_merged.to_str().unwrap(),
                "origin/master",
            ],
        );

        let err = admit_new_workspace_with_gc(&repo, &ws_parent, "HEAD", false, None, |_| {
            Ok(workspace_gc::GcReport {
                dry_run: false,
                trigger: "test".to_string(),
                debounced: false,
                budget_exhausted: false,
                evaluated_candidates: 0,
                remaining_candidates: 0,
                elapsed_ms: 0,
                physical_bytes_reclaimed: 0,
                apparent_bytes_reclaimed: 0,
                reclaimed: vec![],
                would_reclaim: vec![],
                skipped: vec![],
                legacy_plan: vec![],
            })
        })
        .unwrap_err()
        .to_string();

        assert!(err.contains("WORKSPACE_DISK_SPACE_LOW"), "{err}");
        assert!(err.contains("eligible_merged_worktrees=1"), "{err}");
        assert!(
            err.contains("decapod workspace prune-merged --dry-run"),
            "{err}"
        );
    }

    #[test]
    fn validate_preflight_fails_fast_on_workspace_disk_space_low_2869() {
        let temp = tempfile::tempdir().unwrap();
        let origin = temp.path().join("origin.git");
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&repo).unwrap();

        let run_git = |dir: &Path, args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&origin, &["init", "--bare", "--initial-branch=master"]);
        run_git(&repo, &["init", "--quiet", "--initial-branch=master"]);
        run_git(&repo, &["config", "user.name", "Capacity Fixture"]);
        run_git(&repo, &["config", "user.email", "capacity@example.invalid"]);
        run_git(&repo, &["config", "commit.gpgsign", "false"]);
        run_git(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );

        let ws_parent = repo.join(".decapod/workspaces");
        std::fs::create_dir_all(&ws_parent).unwrap();
        std::fs::write(
            repo.join(".decapod/config.toml"),
            format!(
                "[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[workspace]\nmin_free_bytes = {}\n",
                u64::MAX / 2
            ),
        )
        .unwrap();
        run_git(&repo, &["add", ".decapod/config.toml"]);
        run_git(&repo, &["commit", "--quiet", "-m", "commit huge floor"]);
        run_git(&repo, &["push", "--quiet", "-u", "origin", "master"]);

        // One clean merged worktree (reclaimable) and one candidate feature worktree with a new commit.
        let wt_merged = ws_parent.join("wt-clean-merged");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/clean-merged",
                wt_merged.to_str().unwrap(),
                "origin/master",
            ],
        );
        let wt_cand = ws_parent.join("wt-candidate");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/candidate-2869",
                wt_cand.to_str().unwrap(),
                "origin/master",
            ],
        );
        std::fs::write(wt_cand.join("README.md"), "candidate change\n").unwrap();
        run_git(&wt_cand, &["add", "README.md"]);
        run_git(&wt_cand, &["commit", "--quiet", "-m", "candidate commit"]);

        let started = std::time::Instant::now();
        let err =
            crate::core::workspace::verify_fast_structural_readiness_prerequisites(&wt_cand, false)
                .expect_err("validate startup preflight must fail fast on WORKSPACE_DISK_SPACE_LOW")
                .to_string();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "disk preflight must fail fast"
        );
        assert!(err.contains("WORKSPACE_DISK_SPACE_LOW"), "{err}");
        assert!(
            err.contains("decapod workspace prune-merged"),
            "must surface prune-merged reclaim hint: {err}"
        );

        // Verify headroom margin adds on top of 32 GiB default reserve (never lowering it),
        // and explicit committed min_free_bytes = 0 opts out cleanly.
        let default_policy = WorkspaceConfigSection {
            validate_headroom_bytes: Some(2 * GIB),
            ..Default::default()
        };
        let default_floor = default_host_reserve(1024 * GIB);
        assert_eq!(default_floor, 32 * GIB);
        let margin_err = evaluate_validate_disk_headroom(
            &repo,
            &default_policy,
            default_floor,
            2 * GIB,
            33 * GIB,
        )
        .expect_err("33 GiB available must fail when 32 GiB reserve + 2 GiB headroom = 34 GiB")
        .to_string();
        assert!(
            margin_err.contains("WORKSPACE_DISK_SPACE_LOW"),
            "{margin_err}"
        );
        assert!(margin_err.contains("default host reserve"), "{margin_err}");
        assert!(
            margin_err.contains("validate_headroom_bytes"),
            "{margin_err}"
        );
        assert!(
            evaluate_validate_disk_headroom(
                &repo,
                &default_policy,
                default_floor,
                2 * GIB,
                34 * GIB,
            )
            .is_ok()
        );
        let zero_policy = WorkspaceConfigSection {
            min_free_bytes: Some(0),
            ..Default::default()
        };
        assert!(evaluate_validate_disk_headroom(&repo, &zero_policy, 0, 2 * GIB, 0).is_ok());
    }

    #[test]
    fn remote_only_validate_disk_reserve_scopes_default_floor_and_enforces_committed_base_2946() {
        use std::fs;
        let run_git = |dir: &Path, args: &[&str]| {
            let status = Command::new("git")
                .current_dir(dir)
                .args(args)
                .status()
                .expect("git invocation");
            assert!(status.success(), "git {args:?} failed");
        };

        // 1. Bounded remote-preflight default reserve curve: 1% clamped to [512 MiB, 4 GiB].
        assert_eq!(default_remote_validate_reserve(4 * GIB), GIB / 2);
        assert_eq!(default_remote_validate_reserve(200 * GIB), 2 * GIB);
        assert_eq!(default_remote_validate_reserve(1024 * GIB), 4 * GIB);
        // Preserved local-proof default reserve curve stays untouched at 32 GiB max.
        assert_eq!(default_host_reserve(1024 * GIB), 32 * GIB);

        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo-2946");
        fs::create_dir_all(repo.join(".decapod")).unwrap();
        run_git(&repo, &["init", "--quiet", "-b", "master"]);
        run_git(&repo, &["config", "user.email", "test@example.com"]);
        run_git(&repo, &["config", "user.name", "Test User"]);

        // 2. Remote-only committed base: 20 GiB free passes 4 GiB reserve; 3 GiB still fails closed.
        let default_policy = WorkspaceConfigSection::default();
        let remote_floor = default_remote_validate_reserve(1024 * GIB);
        assert_eq!(remote_floor, 4 * GIB);
        assert!(
            evaluate_validate_disk_headroom_with_mode(
                &repo,
                &default_policy,
                true,
                remote_floor,
                0,
                20 * GIB,
            )
            .is_ok()
        );
        let remote_low = evaluate_validate_disk_headroom_with_mode(
            &repo,
            &default_policy,
            true,
            remote_floor,
            0,
            3 * GIB,
        )
        .expect_err("3 GiB must still fail remote-preflight 4 GiB reserve")
        .to_string();
        assert!(
            remote_low.contains("WORKSPACE_DISK_SPACE_LOW"),
            "{remote_low}"
        );
        assert!(
            remote_low.contains("default remote-preflight host reserve"),
            "{remote_low}"
        );

        // 3. Explicit committed min_free_bytes overrides remote-only default unconditionally.
        let explicit_policy = WorkspaceConfigSection {
            min_free_bytes: Some(25 * GIB),
            ..Default::default()
        };
        let explicit_err = evaluate_validate_disk_headroom_with_mode(
            &repo,
            &explicit_policy,
            true,
            25 * GIB,
            0,
            20 * GIB,
        )
        .expect_err("explicit committed min_free_bytes must stay enforced on remote-only repos")
        .to_string();
        assert!(
            explicit_err.contains("committed workspace.min_free_bytes"),
            "{explicit_err}"
        );

        // 4. Local-proof committed base still requires full 32 GiB default reserve at 20 GiB free.
        let local_floor = default_host_reserve(1024 * GIB);
        let local_err = evaluate_validate_disk_headroom_with_mode(
            &repo,
            &default_policy,
            false,
            local_floor,
            0,
            20 * GIB,
        )
        .expect_err("local-proof repo must still enforce 32 GiB default host reserve")
        .to_string();
        assert!(local_err.contains("default host reserve"), "{local_err}");
        assert!(!local_err.contains("remote-preflight"), "{local_err}");

        // 5. Committed-base authority boundary: candidate edits cannot reclassify a local-proof
        //    base commit as remote-only.
        fs::write(
            repo.join(".decapod/config.toml"),
            r#"[repo]
backend = "local"
base_branch = "master"

[proof]
validation_github_actions_preflights = true
[[proof.commands]]
name = "local-unit"
command = "true"
"#,
        )
        .unwrap();
        run_git(&repo, &["add", ".decapod/config.toml"]);
        run_git(&repo, &["commit", "--quiet", "-m", "base local proof"]);
        let local_base = String::from_utf8(
            Command::new("git")
                .current_dir(&repo)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();

        // Candidate removes local commands in working tree; committed base still stays non-remote-only.
        fs::write(
            repo.join(".decapod/config.toml"),
            "[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[proof]\ncommands = []\nvalidation_github_actions_preflights = true\n",
        )
        .unwrap();
        let loaded_local = load_committed_project_config(&repo, &local_base)
            .unwrap()
            .expect("committed config present");
        assert!(
            !loaded_local.proof.uses_remote_only_validation(),
            "candidate working-tree edit must not reclassify committed local-proof base"
        );

        // Once committed on the accepted base, remote-only proof is recognized cleanly.
        run_git(&repo, &["add", ".decapod/config.toml"]);
        run_git(
            &repo,
            &["commit", "--quiet", "-m", "base remote-only proof"],
        );
        let remote_base = String::from_utf8(
            Command::new("git")
                .current_dir(&repo)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_owned();
        let loaded_remote = load_committed_project_config(&repo, &remote_base)
            .unwrap()
            .expect("committed remote config present");
        assert!(
            loaded_remote.proof.uses_remote_only_validation(),
            "committed remote-only proof config must classify as remote-only"
        );
    }
}
