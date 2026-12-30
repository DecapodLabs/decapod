//! Governed pruning of clean, merged, unleased local Decapod worktrees (#2845).
//!
//! Fail-closed eligibility: a worktree under `.decapod/workspaces/` is eligible
//! for removal ONLY when all four invariants hold simultaneously:
//! 1. It is a Decapod-managed git worktree (never the root checkout, never a
//!    symlink or unregistered directory, never externally owned, and never the
//!    currently active `cwd` worktree).
//! 2. Its working tree is completely clean (`git status --porcelain` is empty,
//!    including untracked files).
//! 3. No active, unexpired todo lease is bound to the worktree path, branch, or
//!    task ID/hash.
//! 4. Its `HEAD` commit is an ancestor of the accepted base ref (`origin/main`
//!    or `origin/master`, checked via `git merge-base --is-ancestor`).

use crate::cli::DecapodProjectConfig;
use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::error::DecapodError;
use crate::core::path_policy;
use crate::core::todo::{self, ActiveLeaseRef};
use crate::core::workspace::{self, get_main_repo_root, observe_checkout, worktree_is_dirty};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Deterministic classification for every inspected local worktree entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PruneMergedClassification {
    EligibleMerged,
    SkippedDirty,
    SkippedActiveLease,
    SkippedUnmerged,
    SkippedCurrentWorktree,
    SkippedExternallyOwned,
    SkippedUnregistered,
    SkippedStatusUnavailable,
    SkippedBaseRefUnavailable,
    SkippedRemoveFailed,
}

impl PruneMergedClassification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EligibleMerged => "eligible_merged",
            Self::SkippedDirty => "skipped_dirty",
            Self::SkippedActiveLease => "skipped_active_lease",
            Self::SkippedUnmerged => "skipped_unmerged",
            Self::SkippedCurrentWorktree => "skipped_current_worktree",
            Self::SkippedExternallyOwned => "skipped_externally_owned",
            Self::SkippedUnregistered => "skipped_unregistered",
            Self::SkippedStatusUnavailable => "skipped_status_unavailable",
            Self::SkippedBaseRefUnavailable => "skipped_base_ref_unavailable",
            Self::SkippedRemoveFailed => "skipped_remove_failed",
        }
    }
}

/// Inspection or removal outcome for a single `.decapod/workspaces/*` entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PruneMergedEntry {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub classification: PruneMergedClassification,
    pub detail: String,
    pub estimated_bytes: u64,
    pub removed: bool,
}

/// Deterministic summary returned by `decapod workspace prune-merged`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspacePruneMergedReport {
    pub status: String,
    pub dry_run: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    pub inspected_count: usize,
    pub eligible_count: usize,
    pub pruned_count: usize,
    pub skipped_count: usize,
    pub reclaimable_bytes: u64,
    pub reclaimed_bytes: u64,
    pub entries: Vec<PruneMergedEntry>,
}

/// Read-only inspection of local `.decapod/workspaces/*` entries against the
/// fail-closed `prune-merged` criteria. Never mutates disk or git state.
pub fn inspect_merged_workspaces(
    repo_root: &Path,
) -> Result<WorkspacePruneMergedReport, DecapodError> {
    let process_dir = std::env::current_dir().ok();
    prune_merged_workspaces_with_process_dir(repo_root, true, process_dir.as_deref())
}

/// Inspect (when `dry_run = true`) or remove (when `dry_run = false`) clean,
/// merged, unleased Decapod-managed local worktrees under `.decapod/workspaces/`.
pub fn prune_merged_workspaces(
    repo_root: &Path,
    dry_run: bool,
) -> Result<WorkspacePruneMergedReport, DecapodError> {
    let process_dir = std::env::current_dir().ok();
    prune_merged_workspaces_with_process_dir(repo_root, dry_run, process_dir.as_deref())
}

pub(crate) fn prune_merged_workspaces_with_process_dir(
    repo_root: &Path,
    dry_run: bool,
    process_dir: Option<&Path>,
) -> Result<WorkspacePruneMergedReport, DecapodError> {
    let main_repo = get_main_repo_root(repo_root)?;
    let workspaces_dir = main_repo.join(".decapod").join("workspaces");
    let store_root = main_repo.join(".decapod").join("data");
    let is_cloud = crate::core::cloud_workspace::is_cloud_project(&main_repo);
    if !is_cloud && crate::core::cloud_workspace::is_cloud_project(repo_root) {
        return Err(DecapodError::ValidationError(
            "CLOUD_WORKSPACE_CUTOVER_PRUNE_UNAVAILABLE: run workspace prune-merged from the accepted Local checkout".into(),
        ));
    }

    let base_ref = resolve_accepted_base_ref(&main_repo);

    if !workspaces_dir.is_dir() {
        return Ok(WorkspacePruneMergedReport {
            status: "ok".to_string(),
            dry_run,
            base_ref,
            inspected_count: 0,
            eligible_count: 0,
            pruned_count: 0,
            skipped_count: 0,
            reclaimable_bytes: 0,
            reclaimed_bytes: 0,
            entries: vec![],
        });
    }

    let canonical_main = main_repo.canonicalize().map_err(DecapodError::IoError)?;
    let canonical_workspaces = workspaces_dir
        .canonicalize()
        .map_err(DecapodError::IoError)?;
    if canonical_workspaces != canonical_main.join(".decapod").join("workspaces") {
        return Err(DecapodError::ValidationError(
            "WORKSPACE_OWNERSHIP_UNVERIFIED: managed workspace parent resolves outside the repository; no workspaces were removed".into(),
        ));
    }

    let external_worktree_ids: HashSet<String> = if !is_cloud && store_root.exists() {
        todo::list_externally_provisioned_bindings(&store_root)
            .unwrap_or_default()
            .into_iter()
            .map(|b| b.worktree_id)
            .collect()
    } else {
        HashSet::new()
    };

    // Fail-closed active lease lookup: if todo DB exists and fails to query,
    // abort rather than risking deletion of an actively leased worktree.
    let active_leases: Vec<ActiveLeaseRef> = if !is_cloud && store_root.exists() {
        todo::list_active_unexpired_lease_refs(&store_root)?
    } else {
        vec![]
    };

    let worktrees = list_git_worktrees(&main_repo)?;
    let canonical_main_norm = normalize_path(&canonical_main);

    let mut dir_entries: Vec<PathBuf> = std::fs::read_dir(&workspaces_dir)
        .map_err(DecapodError::IoError)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(DecapodError::IoError)?
        .into_iter()
        .map(|e| e.path())
        .collect();
    dir_entries.sort();

    let mut entries = Vec::new();
    let mut eligible_count = 0usize;
    let mut pruned_count = 0usize;
    let mut reclaimable_bytes = 0u64;
    let mut reclaimed_bytes = 0u64;

    for dir_path in dir_entries {
        let meta = match std::fs::symlink_metadata(&dir_path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_dir() && !meta.file_type().is_symlink() {
            continue;
        }

        let persisted_path =
            path_policy::normalize_persisted_path(&main_repo, &dir_path.to_string_lossy());
        let estimated_bytes = if meta.file_type().is_symlink() {
            0
        } else {
            estimate_dir_bytes(&dir_path)
        };

        // Never follow symlinks or touch anything resolving to the main root checkout.
        if meta.file_type().is_symlink() {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch: None,
                head: None,
                classification: PruneMergedClassification::SkippedUnregistered,
                detail: "symlink under .decapod/workspaces/ is never removed".to_string(),
                estimated_bytes,
                removed: false,
            });
            continue;
        }

        let normalized_dir = normalize_path(&dir_path);
        if normalized_dir == canonical_main_norm {
            continue;
        }

        let wt_info = worktrees.get(&normalized_dir);
        let branch = wt_info.and_then(|w| w.branch.clone());
        let head = wt_info.and_then(|w| w.head.clone());

        // Check (a.1): Must be registered as a git worktree (Decapod-managed).
        let Some(wt) = wt_info else {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::SkippedUnregistered,
                detail: "directory is not a registered git worktree; preserved".to_string(),
                estimated_bytes,
                removed: false,
            });
            continue;
        };

        // Check (a.2): Never prune the currently active cwd worktree.
        if is_process_inside(&dir_path, process_dir) {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::SkippedCurrentWorktree,
                detail: "worktree contains the current process working directory; preserved"
                    .to_string(),
                estimated_bytes,
                removed: false,
            });
            continue;
        }

        // Check (a.3): Never prune externally provisioned worktrees.
        if !external_worktree_ids.is_empty() {
            let candidate_id = observe_checkout(&dir_path).worktree_id;
            if !candidate_id.is_empty() && external_worktree_ids.contains(&candidate_id) {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedExternallyOwned,
                    detail: "worktree is externally provisioned; preserved".to_string(),
                    estimated_bytes,
                    removed: false,
                });
                continue;
            }
        }

        // Check (b): Working tree must be completely clean (including untracked files).
        match worktree_is_dirty(&dir_path) {
            Ok(true) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedDirty,
                    detail: "worktree has uncommitted or untracked changes; preserved".to_string(),
                    estimated_bytes,
                    removed: false,
                });
                continue;
            }
            Err(err) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedStatusUnavailable,
                    detail: format!("could not verify clean git status (fail-closed): {err}"),
                    estimated_bytes,
                    removed: false,
                });
                continue;
            }
            Ok(false) => {}
        }

        // Check (c): No active, unexpired todo lease bound to this worktree/branch/task ID.
        if let Some(lease) = matching_active_lease(
            &dir_path,
            &normalized_dir,
            branch.as_deref(),
            &active_leases,
        ) {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::SkippedActiveLease,
                detail: format!(
                    "bound to active unexpired todo lease '{}' (agent '{}'); preserved",
                    lease.task_id, lease.assigned_to
                ),
                estimated_bytes,
                removed: false,
            });
            continue;
        }

        // Check (d): Worktree HEAD must be an ancestor of the accepted base ref.
        let Some(ref accepted_base) = base_ref else {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::SkippedBaseRefUnavailable,
                detail:
                    "accepted base ref (origin/main or origin/master) is unavailable; preserved"
                        .to_string(),
                estimated_bytes,
                removed: false,
            });
            continue;
        };

        let Some(ref head_oid) = wt.head else {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::SkippedUnmerged,
                detail: "worktree HEAD revision could not be determined; preserved".to_string(),
                estimated_bytes,
                removed: false,
            });
            continue;
        };

        match is_ancestor(&main_repo, head_oid, accepted_base) {
            Ok(true) => {}
            Ok(false) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedUnmerged,
                    detail: format!(
                        "HEAD {head_oid} is not an ancestor of {accepted_base}; preserved"
                    ),
                    estimated_bytes,
                    removed: false,
                });
                continue;
            }
            Err(err) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedUnmerged,
                    detail: format!(
                        "failed to verify merge-base against {accepted_base} (fail-closed): {err}"
                    ),
                    estimated_bytes,
                    removed: false,
                });
                continue;
            }
        }

        // All four invariants hold!
        eligible_count += 1;
        reclaimable_bytes = reclaimable_bytes.saturating_add(estimated_bytes);

        if dry_run {
            entries.push(PruneMergedEntry {
                path: persisted_path,
                branch,
                head,
                classification: PruneMergedClassification::EligibleMerged,
                detail: format!(
                    "clean, unleased worktree merged into {accepted_base} (dry-run: not removed)"
                ),
                estimated_bytes,
                removed: false,
            });
            continue;
        }

        // Execute governed removal via `git worktree remove` (never --force).
        let remove_out = Command::new("git")
            .args([
                "-C",
                main_repo.to_str().unwrap_or("."),
                "worktree",
                "remove",
                dir_path.to_str().unwrap_or("."),
            ])
            .bounded_output(CONTROL_TIMEOUT);

        match remove_out {
            Ok(out) if out.status.success() => {
                pruned_count += 1;
                reclaimed_bytes = reclaimed_bytes.saturating_add(estimated_bytes);
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::EligibleMerged,
                    detail: format!("removed clean merged worktree (merged into {accepted_base})"),
                    estimated_bytes,
                    removed: true,
                });
            }
            Ok(out) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedRemoveFailed,
                    detail: format!(
                        "git worktree remove refused removal: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    ),
                    estimated_bytes,
                    removed: false,
                });
            }
            Err(err) => {
                entries.push(PruneMergedEntry {
                    path: persisted_path,
                    branch,
                    head,
                    classification: PruneMergedClassification::SkippedRemoveFailed,
                    detail: format!("failed to execute git worktree remove: {err}"),
                    estimated_bytes,
                    removed: false,
                });
            }
        }
    }

    if !dry_run && pruned_count > 0 {
        let _ = workspace::prune_stale_worktree_config(&main_repo);
    }

    let inspected_count = entries.len();
    let skipped_count = entries
        .iter()
        .filter(|e| e.classification != PruneMergedClassification::EligibleMerged)
        .count();

    Ok(WorkspacePruneMergedReport {
        status: "ok".to_string(),
        dry_run,
        base_ref,
        inspected_count,
        eligible_count,
        pruned_count,
        skipped_count,
        reclaimable_bytes,
        reclaimed_bytes,
        entries,
    })
}

/// Format a deterministic human-readable text summary for `decapod workspace prune-merged`.
pub fn format_prune_merged_text(report: &WorkspacePruneMergedReport) -> String {
    let mode = if report.dry_run { "dry-run" } else { "apply" };
    let base = report.base_ref.as_deref().unwrap_or("<unavailable>");
    let mut lines = vec![format!(
        "workspace prune-merged ({mode}, base={base}): inspected={} eligible={} pruned={} skipped={} reclaimable_bytes={} reclaimed_bytes={}",
        report.inspected_count,
        report.eligible_count,
        report.pruned_count,
        report.skipped_count,
        report.reclaimable_bytes,
        report.reclaimed_bytes,
    )];
    for entry in &report.entries {
        let branch = entry.branch.as_deref().unwrap_or("<detached>");
        lines.push(format!(
            "  [{}] {} (branch={}, bytes={}): {}",
            entry.classification.as_str(),
            entry.path,
            branch,
            entry.estimated_bytes,
            entry.detail
        ));
    }
    lines.join("\n")
}

struct GitWorktreeInfo {
    branch: Option<String>,
    head: Option<String>,
}

fn list_git_worktrees(main_repo: &Path) -> Result<HashMap<String, GitWorktreeInfo>, DecapodError> {
    let output = Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "worktree",
            "list",
            "--porcelain",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed to list git worktrees: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    let mut map = HashMap::new();
    let mut current_path: Option<String> = None;
    let mut current_branch: Option<String> = None;
    let mut current_head: Option<String> = None;

    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(path) = current_path.take() {
                map.entry(path).or_insert(GitWorktreeInfo {
                    branch: current_branch.take(),
                    head: current_head.take(),
                });
            }
            current_path = Some(normalize_path(Path::new(p.trim())));
        } else if let Some(b) = line.strip_prefix("branch ") {
            current_branch = Some(
                b.trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or(b.trim())
                    .to_string(),
            );
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            current_head = Some(h.trim().to_string());
        }
    }
    if let Some(path) = current_path {
        map.entry(path).or_insert(GitWorktreeInfo {
            branch: current_branch,
            head: current_head,
        });
    }
    Ok(map)
}

fn resolve_accepted_base_ref(main_repo: &Path) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(cfg) = DecapodProjectConfig::load(main_repo)
        && let Some(configured) = cfg.repo.base_branch.as_deref().map(str::trim)
        && !configured.is_empty()
    {
        candidates.push(format!("origin/{configured}"));
    }
    for fallback in ["origin/main", "origin/master"] {
        if !candidates.iter().any(|c| c == fallback) {
            candidates.push(fallback.to_string());
        }
    }

    for candidate in candidates {
        let full_ref = format!("refs/remotes/{candidate}");
        let ok = Command::new("git")
            .args([
                "-C",
                main_repo.to_str().unwrap_or("."),
                "rev-parse",
                "--verify",
                "--quiet",
                &full_ref,
            ])
            .bounded_output(CONTROL_TIMEOUT)
            .ok()
            .is_some_and(|o| o.status.success());
        if ok {
            return Some(candidate);
        }
    }
    None
}

fn is_ancestor(main_repo: &Path, commit_oid: &str, base_ref: &str) -> Result<bool, DecapodError> {
    let out = Command::new("git")
        .args([
            "-C",
            main_repo.to_str().unwrap_or("."),
            "merge-base",
            "--is-ancestor",
            commit_oid,
            base_ref,
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(DecapodError::ValidationError(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        )),
    }
}

fn matching_active_lease<'a>(
    dir_path: &Path,
    normalized_dir: &str,
    branch: Option<&str>,
    leases: &'a [ActiveLeaseRef],
) -> Option<&'a ActiveLeaseRef> {
    let dir_name_lower = dir_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let branch_lower = branch.unwrap_or("").to_ascii_lowercase();

    for lease in leases {
        if !lease.dir_path.trim().is_empty() {
            let lease_norm = normalize_path(Path::new(&lease.dir_path));
            if lease_norm == normalized_dir {
                return Some(lease);
            }
        }
        let id_lower = lease.task_id.to_ascii_lowercase();
        if !id_lower.is_empty()
            && (dir_name_lower.contains(&id_lower) || branch_lower.contains(&id_lower))
        {
            return Some(lease);
        }
        let hash_lower = lease.hash.to_ascii_lowercase();
        if !hash_lower.is_empty()
            && (dir_name_lower.contains(&hash_lower) || branch_lower.contains(&hash_lower))
        {
            return Some(lease);
        }
    }
    None
}

fn normalize_path(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn is_process_inside(workspace: &Path, process_dir: Option<&Path>) -> bool {
    let Some(process_dir) = process_dir else {
        return false;
    };
    let proc_canon =
        std::fs::canonicalize(process_dir).unwrap_or_else(|_| process_dir.to_path_buf());
    let ws_canon = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    proc_canon.starts_with(ws_canon)
}

fn estimate_dir_bytes(path: &Path) -> u64 {
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .fold(0u64, |acc, m| acc.saturating_add(m.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::todo;
    use tempfile::TempDir;

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git invocation failed");
        assert!(
            out.status.success(),
            "git {:?} in {} failed:\nstdout: {}\nstderr: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn init_repo_with_origin() -> (TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let origin_dir = temp.path().join("origin.git");
        let repo_dir = temp.path().join("repo");
        std::fs::create_dir_all(&origin_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();

        run_git(&origin_dir, &["init", "--bare", "--initial-branch=master"]);
        run_git(&repo_dir, &["init", "--initial-branch=master"]);
        run_git(&repo_dir, &["config", "user.name", "Prune Merged Test"]);
        run_git(
            &repo_dir,
            &["config", "user.email", "prune-merged@example.invalid"],
        );
        run_git(&repo_dir, &["config", "commit.gpgsign", "false"]);
        run_git(
            &repo_dir,
            &["remote", "add", "origin", origin_dir.to_str().unwrap()],
        );

        std::fs::create_dir_all(repo_dir.join(".decapod/workspaces")).unwrap();
        std::fs::create_dir_all(repo_dir.join(".decapod/data")).unwrap();
        std::fs::write(
            repo_dir.join(".decapod/config.toml"),
            "[repo]\nbackend = \"sqlite\"\nbase_branch = \"master\"\n",
        )
        .unwrap();
        std::fs::write(repo_dir.join("README.md"), "initial\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "initial commit"]);
        run_git(&repo_dir, &["push", "-u", "origin", "master"]);

        (temp, repo_dir, origin_dir)
    }

    #[test]
    fn prune_merged_enforces_fail_closed_eligibility_and_dry_run_vs_apply() {
        let (_temp, repo, _origin) = init_repo_with_origin();
        let ws_parent = repo.join(".decapod/workspaces");
        let store_root = repo.join(".decapod/data");

        // Initialize todo DB and record an active unexpired lease for task_leased
        // plus an expired lease for task_expired to verify unexpired-only blocking.
        todo::initialize_todo_db(&store_root).unwrap();
        let db_path = todo::todo_db_path(&store_root);
        let conn = crate::db::db_connect(&db_path.to_string_lossy()).unwrap();
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let future_exp = format!("{}Z", now_secs + 3600);
        let past_exp = format!("{}Z", now_secs.saturating_sub(3600));
        let now_ts = format!("{now_secs}Z");
        let leased_task_id = "feat_01leasedtask999";
        let expired_task_id = "feat_01expiredtask888";
        conn.execute(
            "INSERT INTO tasks (id, hash, title, status, created_at, updated_at, dir_path, scope, priority, category, assigned_to, lease_expires_at, lease_lifecycle)
             VALUES (?1, 'leased99', 'Active leased task', 'open', ?2, ?2, '', 'repo', 'medium', 'feature', 'agent-active', ?3, 'claimed')",
            [leased_task_id, &now_ts, &future_exp],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks (id, hash, title, status, created_at, updated_at, dir_path, scope, priority, category, assigned_to, lease_expires_at, lease_lifecycle)
             VALUES (?1, 'expired8', 'Expired leased task', 'open', ?2, ?2, '', 'repo', 'medium', 'feature', 'agent-stale', ?3, 'claimed')",
            [expired_task_id, &now_ts, &past_exp],
        )
        .unwrap();
        drop(conn);

        // (a) Merged & clean worktree (with an EXPIRED lease) -> eligible_merged
        let wt_merged = ws_parent.join(format!("wt-a-merged-{expired_task_id}"));
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                &format!("agent/test/{expired_task_id}-merged-clean"),
                wt_merged.to_str().unwrap(),
                "origin/master",
            ],
        );

        // (b) Merged but dirty worktree (untracked file) -> skipped_dirty
        let wt_dirty = ws_parent.join("wt-b-dirty");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/dirty",
                wt_dirty.to_str().unwrap(),
                "origin/master",
            ],
        );
        std::fs::write(wt_dirty.join("untracked.txt"), "keep me\n").unwrap();

        // (c) Clean but unmerged worktree (extra commit not on origin/master) -> skipped_unmerged
        let wt_unmerged = ws_parent.join("wt-c-unmerged");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/unmerged",
                wt_unmerged.to_str().unwrap(),
                "origin/master",
            ],
        );
        std::fs::write(wt_unmerged.join("wip.txt"), "unmerged work\n").unwrap();
        run_git(&wt_unmerged, &["add", "wip.txt"]);
        run_git(&wt_unmerged, &["commit", "-m", "unmerged commit"]);

        // (d) Merged & clean, but bound to active unexpired todo lease -> skipped_active_lease
        let wt_leased = ws_parent.join(format!("wt-d-{leased_task_id}"));
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                &format!("agent/agent-active/{leased_task_id}-work"),
                wt_leased.to_str().unwrap(),
                "origin/master",
            ],
        );

        // (e) Merged & clean, but is current process cwd -> skipped_current_worktree
        let wt_current = ws_parent.join("wt-e-current");
        run_git(
            &repo,
            &[
                "worktree",
                "add",
                "-b",
                "agent/test/current",
                wt_current.to_str().unwrap(),
                "origin/master",
            ],
        );

        // Step 1: Dry-run reports exact classifications and deletes nothing.
        let dry = prune_merged_workspaces_with_process_dir(&repo, true, Some(&wt_current)).unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.base_ref.as_deref(), Some("origin/master"));
        assert_eq!(dry.inspected_count, 5);
        assert_eq!(dry.eligible_count, 1);
        assert_eq!(dry.pruned_count, 0);
        assert_eq!(dry.skipped_count, 4);
        assert!(dry.reclaimable_bytes > 0);
        assert_eq!(dry.reclaimed_bytes, 0);

        let by_suffix = |suffix: &str| {
            dry.entries
                .iter()
                .find(|e| e.path.ends_with(suffix))
                .expect("missing entry")
        };
        assert_eq!(
            by_suffix(&format!("wt-a-merged-{expired_task_id}")).classification,
            PruneMergedClassification::EligibleMerged
        );
        assert!(!by_suffix(&format!("wt-a-merged-{expired_task_id}")).removed);
        assert_eq!(
            by_suffix("wt-b-dirty").classification,
            PruneMergedClassification::SkippedDirty
        );
        assert_eq!(
            by_suffix("wt-c-unmerged").classification,
            PruneMergedClassification::SkippedUnmerged
        );
        assert_eq!(
            by_suffix(&format!("wt-d-{leased_task_id}")).classification,
            PruneMergedClassification::SkippedActiveLease
        );
        assert_eq!(
            by_suffix("wt-e-current").classification,
            PruneMergedClassification::SkippedCurrentWorktree
        );
        // Verify nothing was deleted during dry-run
        assert!(wt_merged.exists());
        assert!(repo.join("README.md").exists());

        // Step 2: Real apply removes ONLY the merged-clean unleased non-cwd worktree.
        let applied =
            prune_merged_workspaces_with_process_dir(&repo, false, Some(&wt_current)).unwrap();
        assert!(!applied.dry_run);
        assert_eq!(applied.eligible_count, 1);
        assert_eq!(applied.pruned_count, 1);
        assert_eq!(applied.skipped_count, 4);
        assert!(applied.reclaimed_bytes > 0);

        // (a) pruned!
        assert!(
            !wt_merged.exists(),
            "merged-clean worktree should be removed"
        );
        // (b), (c), (d), (e), and root checkout preserved!
        assert!(wt_dirty.exists(), "dirty worktree must be preserved");
        assert!(wt_unmerged.exists(), "unmerged worktree must be preserved");
        assert!(
            wt_leased.exists(),
            "active-leased worktree must be preserved"
        );
        assert!(
            wt_current.exists(),
            "current cwd worktree must be preserved"
        );
        assert!(repo.exists(), "root checkout must never be touched");
        assert!(repo.join("README.md").exists());
    }
}
