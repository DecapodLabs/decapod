//! Mandatory offline one-shot watcher observation for the slim kernel (#2803).
//!
//! Executes read-only repository and health-SLA probes against the active
//! checkout (clean repo, git worktree, or detached HEAD) without requiring any
//! optional plugin installation, and emits the canonical `watcher.run` event
//! into the `watcher` event stream only when every enabled probe succeeds.
//!
//! Real probe failures return an error and never fabricate a fresh watcher
//! observation event.

use crate::core::error;
use crate::core::events;
use crate::core::external_action::{self, ExternalCapability};
use crate::core::store::Store;
use crate::health;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Watchlist {
    pub check_repo_dirty: bool,
    pub check_proof_slas: bool,
    pub check_archives: bool,
    pub check_protected_branches: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct WatcherReport {
    pub ts: String,
    pub repo_dirty: Option<bool>,
    pub stale_claims: Vec<String>,
    pub missing_archives: Vec<String>,
    pub protected_branch_violations: Vec<ProtectedBranchViolation>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ProtectedBranchViolation {
    pub branch: String,
    pub violation_type: String,
    pub commit_hash: Option<String>,
    pub message: String,
}

pub fn run_watcher(store: &Store) -> Result<WatcherReport, error::DecapodError> {
    let repo_root = store
        .root
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| store.root.clone());
    run_watcher_in_repo(store, &repo_root)
}

pub fn run_watcher_in_repo(
    store: &Store,
    repo_root: &Path,
) -> Result<WatcherReport, error::DecapodError> {
    let watchlist_path = store.root.join("WATCHLIST.json");
    let watchlist = if watchlist_path.exists() {
        let content = fs::read_to_string(&watchlist_path).map_err(error::DecapodError::IoError)?;
        serde_json::from_str(&content).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "WATCHER_PROBE_FAILED: invalid WATCHLIST.json at {}: {e}",
                watchlist_path.display()
            ))
        })?
    } else {
        default_watchlist()
    };

    let mut report = WatcherReport {
        ts: now_iso(),
        repo_dirty: None,
        stale_claims: Vec::new(),
        missing_archives: Vec::new(),
        protected_branch_violations: Vec::new(),
    };

    if watchlist.check_protected_branches {
        let protected = ["master", "main", "production", "stable"];

        // Probe current branch (detached HEAD returns "HEAD" with exit 0).
        let out = external_action::execute(
            &store.root,
            ExternalCapability::VcsRead,
            "watcher.current_branch",
            "git",
            &["rev-parse", "--abbrev-ref", "HEAD"],
            repo_root,
        )
        .map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "WATCHER_PROBE_FAILED: git rev-parse --abbrev-ref HEAD failed: {e}"
            ))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(error::DecapodError::ValidationError(format!(
                "WATCHER_PROBE_FAILED: git rev-parse --abbrev-ref HEAD exited with {}: {}",
                out.status, stderr
            )));
        }
        let current_branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let is_protected = protected.iter().any(|p| current_branch == *p)
            || current_branch.starts_with("release/");
        if is_protected {
            report
                .protected_branch_violations
                .push(ProtectedBranchViolation {
                    branch: current_branch.clone(),
                    violation_type: "current_on_protected".to_string(),
                    commit_hash: None,
                    message: format!(
                        "Watcher detected work on protected branch '{current_branch}' - implementation must use working branch"
                    ),
                });
        }

        // Check for unpushed commits to origin/HEAD when origin/HEAD ref exists.
        let origin_head_exists = external_action::execute(
            &store.root,
            ExternalCapability::VcsRead,
            "watcher.origin_head_check",
            "git",
            &["rev-parse", "--verify", "--quiet", "origin/HEAD"],
            repo_root,
        )
        .map(|o| o.status.success())
        .unwrap_or(false);

        if origin_head_exists {
            let out = external_action::execute(
                &store.root,
                ExternalCapability::VcsRead,
                "watcher.ahead_behind",
                "git",
                &["rev-list", "--left-right", "--count", "HEAD...origin/HEAD"],
                repo_root,
            )
            .map_err(|e| {
                error::DecapodError::ValidationError(format!(
                    "WATCHER_PROBE_FAILED: git rev-list ahead/behind failed: {e}"
                ))
            })?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(error::DecapodError::ValidationError(format!(
                    "WATCHER_PROBE_FAILED: git rev-list ahead/behind exited with {}: {}",
                    out.status, stderr
                )));
            }
            let counts = String::from_utf8_lossy(&out.stdout);
            let parts: Vec<&str> = counts.split_whitespace().collect();
            if parts.len() >= 2 {
                let ahead: u32 = parts[0].parse().unwrap_or(0);
                if ahead > 0 {
                    let commit_output = external_action::execute(
                        &store.root,
                        ExternalCapability::VcsRead,
                        "watcher.last_commit",
                        "git",
                        &["rev-list", "--format=%H", "-n1", "HEAD"],
                        repo_root,
                    );
                    let commit_hash = commit_output
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                    report
                        .protected_branch_violations
                        .push(ProtectedBranchViolation {
                            branch: "origin/HEAD".to_string(),
                            violation_type: "unpushed_to_protected".to_string(),
                            commit_hash,
                            message: format!(
                                "Watcher detected {ahead} unpushed commit(s) to protected branch"
                            ),
                        });
                }
            }
        }
    }

    if watchlist.check_repo_dirty {
        let out = external_action::execute(
            &store.root,
            ExternalCapability::VcsRead,
            "watcher.repo_dirty",
            "git",
            &["status", "--porcelain"],
            repo_root,
        )
        .map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "WATCHER_PROBE_FAILED: git status --porcelain failed: {e}"
            ))
        })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(error::DecapodError::ValidationError(format!(
                "WATCHER_PROBE_FAILED: git status --porcelain exited with {}: {}",
                out.status, stderr
            )));
        }
        report.repo_dirty = Some(!out.stdout.is_empty());
    }

    if watchlist.check_proof_slas {
        health::initialize_health_db(&store.root)?;
        let all_health = health::get_all_health(store)?;
        for (id, state, _) in all_health {
            if state == health::HealthState::STALE || state == health::HealthState::CONTRADICTED {
                report.stale_claims.push(id);
            }
        }
    }

    if watchlist.check_archives {
        let archive_dir = store.root.join("memory/archive");
        if !archive_dir.exists() {
            report
                .missing_archives
                .push("archive_directory_missing".to_string());
        }
    }

    // RUNTIME PURITY: Watcher only appends its canonical observation event
    // after all enabled probes succeed.
    log_watcher_event(store, &report)?;

    Ok(report)
}

fn default_watchlist() -> Watchlist {
    Watchlist {
        check_repo_dirty: true,
        check_proof_slas: true,
        check_archives: true,
        check_protected_branches: true,
    }
}

fn log_watcher_event(store: &Store, report: &WatcherReport) -> Result<(), error::DecapodError> {
    let event = serde_json::json!({
        "ts": report.ts,
        "event_type": "watcher.run",
        "report": report
    });
    events::append(&store.root, events::WATCHER, &event)?;
    Ok(())
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}
