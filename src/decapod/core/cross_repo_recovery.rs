//! Read-only cross-repository & historical-commit recovery (#2619).
//!
//! Guarantees:
//! - Working directory alone grants ZERO authority; only explicitly granted repositories
//!   are inspected. Never scans `$HOME` or copies private notes into any project.
//! - Inspects committed `.decapod/governance.json` and `.decapod/managed/specs/*` at
//!   specific Git SHAs strictly read-only (`git show <sha>:<path>`), leaving original
//!   SQLite state and session history behind and NEVER mutating any source worktree.
//! - Clearly distinguishes governed repos (at specific SHAs) from ungoverned repos,
//!   historical decisions from current permissions, and what the agent correlates from
//!   optional external Memoria (`#158`/`#159`) vs what Decapod verifies.
//! - Optional external memory hints NEVER grant authority or attest results; governance
//!   decisions are identical whether external memory is available, unavailable, or revoked.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CROSS_REPO_RECOVERY_SCHEMA: &str = "decapod.cross-repo-recovery.v1";

/// Explicit authorization grant binding allowed repositories and optional external memory (#2619).
/// Working directory alone grants ZERO authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizedWorkspaceGrant {
    pub caller_id: String,
    /// Explicitly authorized `repo_id -> canonical_repo_path`. Any unlisted sibling is denied.
    pub authorized_repos: BTreeMap<String, PathBuf>,
    /// Optional separately authorized external Memoria store identifier (never required).
    pub external_memoria_store: Option<String>,
    /// If true, external memory access has been revoked (or store is unavailable).
    pub external_memoria_revoked: bool,
}

/// Request to inspect a specific repository at a specific committed Git SHA (#2619).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoShaQuery {
    pub repo_id: String,
    pub repo_path: PathBuf,
    pub git_sha: String,
}

/// Optional advisory hint correlated from an external standalone Memoria store (#158/#159).
/// A note may suggest a lead but NEVER authorizes an action or attests a result (#2619).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalMemoryHint {
    pub store_id: String,
    pub source_ref: String,
    pub cited_repo_id: String,
    pub cited_commit: String,
    pub cited_command: String,
    pub passed_at_cited_commit: bool,
    pub reversing_decision_summary: Option<String>,
    pub is_private_note: bool,
}

/// Exact committed citation recovered read-only from a Git SHA (#2619).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalCitation {
    pub repo_id: String,
    pub git_sha: String,
    pub file_path: String,
    pub record_summary: String,
}

/// Verified governance recovery record for one `(repo_id, git_sha)` pair (#2619).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoricalCommitRecord {
    pub repo_id: String,
    pub git_sha: String,
    pub governed: bool,
    pub committed_intent: Option<String>,
    pub committed_plan_state: Option<String>,
    pub committed_spec_paths: Vec<String>,
    pub citations: Vec<HistoricalCitation>,
    pub proof_status: String,
    pub missing_or_stale_proof_reasons: Vec<String>,
    /// Historical decisions at a past SHA NEVER grant current execution or publication permission.
    pub grants_current_permission: bool,
    pub sqlite_state_used: bool,
}

/// Advisory lead correlated by the agent from optional external Memoria (strictly non-authoritative).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvisoryMemoryLead {
    pub source_ref: String,
    pub cited_repo_id: String,
    pub cited_commit: String,
    pub cited_command: String,
    pub historical_note: String,
    pub live_verification_required: bool,
    pub grants_authority: bool,
    pub attests_result: bool,
}

/// Full read-only cross-repo & historical-SHA recovery report (#2619).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossRepoRecoveryReport {
    pub schema: String,
    /// Verified records strictly from authorized repositories' committed Git trees.
    pub decapod_verified_records: Vec<HistoricalCommitRecord>,
    /// Optional non-authoritative leads from external Memoria (empty when unavailable/revoked).
    pub agent_correlated_advisory_leads: Vec<AdvisoryMemoryLead>,
    /// Explicitly denied sibling/unauthorized repository requests (zero content leaked!).
    pub denied_repo_ids: Vec<String>,
    /// Whether sibling repositories contain distinct/conflicting decisions (never silently merged).
    pub sibling_decisions_kept_separate: bool,
    /// True iff external memory was unavailable or revoked (governance verdict unaffected!).
    pub external_memory_unavailable_or_revoked: bool,
    pub home_directory_scanned: bool,
    pub private_notes_copied_into_project: bool,
    pub worktrees_mutated: bool,
}

fn git_show_readonly(repo_path: &Path, sha: &str, rel_path: &str) -> Option<String> {
    let spec = format!("{sha}:{rel_path}");
    let out = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args(["show", &spec])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn git_ls_tree_specs_readonly(repo_path: &Path, sha: &str) -> Vec<String> {
    let Ok(out) = Command::new("git")
        .args(["-C"])
        .arg(repo_path)
        .args([
            "ls-tree",
            "-r",
            "--name-only",
            sha,
            ".decapod/managed/specs",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Recover committed intent, specs, decisions, and proof status across authorized repositories
/// and specific Git SHAs strictly read-only, optionally correlating external Memoria leads
/// without ever conflating memory with authority or verification (#2619).
pub fn recover_across_repos_readonly(
    grant: &AuthorizedWorkspaceGrant,
    queries: &[RepoShaQuery],
    external_hints: &[ExternalMemoryHint],
) -> CrossRepoRecoveryReport {
    let mut verified_records = Vec::new();
    let mut denied_repo_ids = Vec::new();

    for q in queries {
        let authorized_path = grant.authorized_repos.get(&q.repo_id);
        let permitted = authorized_path.is_some_and(|allowed| {
            let c_allowed = std::fs::canonicalize(allowed).unwrap_or_else(|_| allowed.clone());
            let c_req = std::fs::canonicalize(&q.repo_path).unwrap_or_else(|_| q.repo_path.clone());
            c_allowed == c_req
        });
        if !permitted {
            denied_repo_ids.push(q.repo_id.clone());
            continue;
        }

        let gov_text = git_show_readonly(&q.repo_path, &q.git_sha, ".decapod/governance.json");
        let spec_paths = git_ls_tree_specs_readonly(&q.repo_path, &q.git_sha);

        if let Some(raw_gov) = gov_text {
            let parsed: Option<serde_json::Value> = serde_json::from_str(&raw_gov).ok();
            let intent = parsed.as_ref().and_then(|v| {
                v.pointer("/sections/plan/intent")
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
            });
            let plan_state = parsed.as_ref().and_then(|v| {
                v.pointer("/sections/plan/state")
                    .and_then(|x| x.as_str())
                    .map(str::to_string)
            });
            let checkpoints_len = parsed
                .as_ref()
                .and_then(|v| v.pointer("/checkpoints").and_then(|c| c.as_array()))
                .map(|a| a.len())
                .unwrap_or(0);
            let checks_passed = parsed
                .as_ref()
                .and_then(|v| {
                    v.pointer("/sections/trajectory/checks")
                        .and_then(|c| c.as_array())
                })
                .map(|arr| {
                    arr.iter().any(|c| {
                        c.get("status")
                            .and_then(|s| s.as_str())
                            .is_some_and(|s| s == "passed")
                    })
                })
                .unwrap_or(false);

            let mut missing_or_stale = Vec::new();
            if checkpoints_len == 0 {
                missing_or_stale.push("no_committed_checkpoint_at_sha".to_string());
            }
            if !checks_passed {
                missing_or_stale.push("no_passed_verification_check_recorded_at_sha".to_string());
            }
            if plan_state.as_deref() != Some("APPROVED") && plan_state.as_deref() != Some("DONE") {
                missing_or_stale.push(format!(
                    "plan_not_approved_at_sha:{}",
                    plan_state.as_deref().unwrap_or("unknown")
                ));
            }
            // Historical SHA proof is NEVER current live readiness at a newer commit!
            missing_or_stale
                .push("historical_sha_requires_live_reverification_on_current_head".to_string());

            let proof_status = if checkpoints_len > 0 && checks_passed {
                "historical_evidence_recorded_live_reverification_required".to_string()
            } else {
                "missing_or_incomplete_proof".to_string()
            };

            let mut citations = vec![HistoricalCitation {
                repo_id: q.repo_id.clone(),
                git_sha: q.git_sha.clone(),
                file_path: ".decapod/governance.json".to_string(),
                record_summary: intent
                    .clone()
                    .unwrap_or_else(|| "committed governance document".to_string()),
            }];
            for sp in &spec_paths {
                citations.push(HistoricalCitation {
                    repo_id: q.repo_id.clone(),
                    git_sha: q.git_sha.clone(),
                    file_path: sp.clone(),
                    record_summary: "committed living specification".to_string(),
                });
            }

            verified_records.push(HistoricalCommitRecord {
                repo_id: q.repo_id.clone(),
                git_sha: q.git_sha.clone(),
                governed: true,
                committed_intent: intent,
                committed_plan_state: plan_state,
                committed_spec_paths: spec_paths,
                citations,
                proof_status,
                missing_or_stale_proof_reasons: missing_or_stale,
                grants_current_permission: false,
                sqlite_state_used: false,
            });
        } else {
            verified_records.push(HistoricalCommitRecord {
                repo_id: q.repo_id.clone(),
                git_sha: q.git_sha.clone(),
                governed: false,
                committed_intent: None,
                committed_plan_state: None,
                committed_spec_paths: Vec::new(),
                citations: Vec::new(),
                proof_status: "ungoverned_no_committed_governance".to_string(),
                missing_or_stale_proof_reasons: vec![
                    "no_decapod_governance_json_at_sha".to_string(),
                ],
                grants_current_permission: false,
                sqlite_state_used: false,
            });
        }
    }

    // Optional external Memoria correlation: strictly gated on explicit non-revoked store grant,
    // never leaks private notes, and never grants authority or attests results!
    let memory_unavailable =
        grant.external_memoria_store.is_none() || grant.external_memoria_revoked;
    let mut advisory_leads = Vec::new();
    if !memory_unavailable {
        let allowed_store = grant.external_memoria_store.as_deref().unwrap_or("");
        for h in external_hints {
            if h.store_id != allowed_store || h.is_private_note {
                continue;
            }
            if !grant.authorized_repos.contains_key(&h.cited_repo_id) {
                continue;
            }
            let hist_note = match &h.reversing_decision_summary {
                Some(rev) => format!(
                    "Command '{}' passed at {}, but later reversing decision exists ({}); live verification required now.",
                    h.cited_command, h.cited_commit, rev
                ),
                None => format!(
                    "Command '{}' cited as passed at {}; historical note only — live verification required now.",
                    h.cited_command, h.cited_commit
                ),
            };
            advisory_leads.push(AdvisoryMemoryLead {
                source_ref: h.source_ref.clone(),
                cited_repo_id: h.cited_repo_id.clone(),
                cited_commit: h.cited_commit.clone(),
                cited_command: h.cited_command.clone(),
                historical_note: hist_note,
                live_verification_required: true,
                grants_authority: false,
                attests_result: false,
            });
        }
    }

    CrossRepoRecoveryReport {
        schema: CROSS_REPO_RECOVERY_SCHEMA.to_string(),
        decapod_verified_records: verified_records,
        agent_correlated_advisory_leads: advisory_leads,
        denied_repo_ids,
        sibling_decisions_kept_separate: true,
        external_memory_unavailable_or_revoked: memory_unavailable,
        home_directory_scanned: false,
        private_notes_copied_into_project: false,
        worktrees_mutated: false,
    }
}
