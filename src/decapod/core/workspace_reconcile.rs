//! Read-only merge reconciliation preview and deterministic projection-only
//! recovery for claimed isolated workspaces (#2108).
//!
//! Preview runs `git merge-tree --write-tree` inside a disposable scratch
//! `GIT_OBJECT_DIRECTORY` with a C-quoted alternate pointing at the repository
//! object store so Git objects, the index, and the worktree remain byte-for-byte
//! unchanged.
//!
//! Write-side recovery reuses [`crate::core::governance_document::reconcile_merge`]
//! and [`crate::core::project_specs::refresh_specs_from_codebase`] to resolve
//! projection-only conflicts deterministically while preserving authored prose
//! and signed parent history, refusing overlapping authored specs, reviewed
//! configuration drift, source conflicts, or concurrent accepted-base advances,
//! and surfacing post-merge `STALE_SPEC_REVIEW` obligations.

use crate::cli::DecapodProjectConfig;
use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::error::DecapodError;
use crate::core::governance_document::{self, GOVERNANCE_PATH};
use crate::core::project_specs;
use crate::core::workspace;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const CODEBASE_ATTESTATION_START: &str = "<!-- decapod:codebase-attestation:start -->";
const CODEBASE_ATTESTATION_END: &str = "<!-- decapod:codebase-attestation:end -->";
const CODEBASE_CONTRACT_START: &str = "<!-- decapod:codebase-contract:start -->";
const CODEBASE_CONTRACT_END: &str = "<!-- decapod:codebase-contract:end -->";
const DECLARED_CAPABILITIES_START: &str = "<!-- decapod:declared-capabilities:start -->";
const DECLARED_CAPABILITIES_END: &str = "<!-- decapod:declared-capabilities:end -->";
const CAPABILITY_OVERLAY_PREFIX: &str = "<!-- decapod:capability-overlay:";
const CAPABILITY_OVERLAY_END_SUFFIX: &str = ":end -->";

const NORMALIZABLE_GENERATED_BLOCKS: &[(&str, &str)] = &[
    (CODEBASE_ATTESTATION_START, CODEBASE_ATTESTATION_END),
    (CODEBASE_CONTRACT_START, CODEBASE_CONTRACT_END),
    (DECLARED_CAPABILITIES_START, DECLARED_CAPABILITIES_END),
];

const REVIEWED_CONFIG_PATHS: &[&str] = &[".decapod/config.toml", ".decapod/OVERRIDE.md"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeConflictFamily {
    ManagedSpecProjection,
    AuthoredSpecReview,
    ManagedSpecManifest,
    GovernanceLineage,
    ReviewedConfiguration,
    SourceConflict,
    ManualReview,
}

impl MergeConflictFamily {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ManagedSpecProjection => "managed_spec_projection",
            Self::AuthoredSpecReview => "authored_spec_review",
            Self::ManagedSpecManifest => "managed_spec_manifest",
            Self::GovernanceLineage => "governance_lineage",
            Self::ReviewedConfiguration => "reviewed_configuration",
            Self::SourceConflict => "source_conflict",
            Self::ManualReview => "manual_review",
        }
    }

    pub fn is_projection_family(self) -> bool {
        matches!(
            self,
            Self::ManagedSpecProjection | Self::ManagedSpecManifest | Self::GovernanceLineage
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationConflictPath {
    pub path: String,
    pub family: MergeConflictFamily,
    pub auto_recoverable: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReconciliationStatus {
    UpToDate,
    Clean,
    RecoverableProjectionOnly,
    ManualResolutionRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceReconciliationPreview {
    pub schema_version: String,
    pub mode: String,
    pub workspace_branch: String,
    pub base_branch: String,
    pub base_ref: String,
    pub head_commit: String,
    pub base_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_base: Option<String>,
    pub status: ReconciliationStatus,
    pub auto_recoverable: bool,
    pub mutated: bool,
    pub conflicts: Vec<ReconciliationConflictPath>,
    pub recoverable_paths: Vec<String>,
    pub blocking_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub governance_preflight_error: Option<String>,
    pub next_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconciliationStep {
    pub step: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecReviewStatusSummary {
    pub fresh: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_or_missing_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceReconciliationApplyReport {
    pub schema_version: String,
    pub mode: String,
    pub workspace_branch: String,
    pub base_branch: String,
    pub base_ref: String,
    pub previous_head_commit: String,
    pub base_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resulting_head_commit: Option<String>,
    pub merge_committed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<String>,
    pub recovered_spec_paths: Vec<String>,
    pub refreshed_manifest: bool,
    pub governance_reconciled: bool,
    pub completed_steps: Vec<ReconciliationStep>,
    pub spec_review: SpecReviewStatusSummary,
    pub next_required_steps: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ReconcileOptions {
    pub apply: bool,
    pub commit: bool,
    pub base_branch: Option<String>,
    pub checkpoint_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum WorkspaceReconciliationReport {
    Preview(WorkspaceReconciliationPreview),
    Applied(WorkspaceReconciliationApplyReport),
}

/// Preview merge reconciliation for the current branch against the configured
/// (or explicit) base branch without mutating Git objects, index, or worktree.
pub fn preview_workspace_reconciliation(
    repo_root: &Path,
    base_branch: Option<&str>,
) -> Result<WorkspaceReconciliationPreview, DecapodError> {
    let base = workspace::resolve_base_branch(repo_root, base_branch);
    let head = current_branch_name(repo_root)?;
    preview_branch_reconciliation(repo_root, &base, &head)
}

/// Read-only conflict preview between an explicit branch/commit and base branch.
///
/// Uses a disposable scratch `GIT_OBJECT_DIRECTORY` with a C-quoted alternate
/// so the repository's object store, index, and working tree stay untouched.
pub fn preview_branch_reconciliation(
    repo_root: &Path,
    base_branch: &str,
    head_branch: &str,
) -> Result<WorkspaceReconciliationPreview, DecapodError> {
    let base_ref = workspace::base_ref_for_branch(repo_root, base_branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "AUTOREMEDIABLE_VALIDATION_ERROR code=PR_BASE_REF_MISSING severity=transient auto_remediable=true audience=agent agent_action=\"fetch the configured base branch, then rerun publication\" user_note=\"The configured PR base is not available in local Git metadata.\"\nCannot preflight merge conflicts: base branch '{base_branch}' is missing locally. Fetch origin/{base_branch} and retry."
        ))
    })?;
    let base_commit = resolve_commit(repo_root, &base_ref)?;
    let head_commit = resolve_commit(repo_root, head_branch)?;
    let merge_base = git_stdout_trimmed(
        repo_root,
        &["merge-base", "--all", &head_commit, &base_commit],
    )
    .filter(|bases| !bases.is_empty() && !bases.contains('\n'));

    if is_ancestor(repo_root, &base_commit, &head_commit) {
        return Ok(WorkspaceReconciliationPreview {
            schema_version: "1.0.0".to_string(),
            mode: "preview".to_string(),
            workspace_branch: head_branch.to_string(),
            base_branch: base_branch.to_string(),
            base_ref,
            head_commit,
            base_commit,
            merge_base,
            status: ReconciliationStatus::UpToDate,
            auto_recoverable: true,
            mutated: false,
            conflicts: Vec::new(),
            recoverable_paths: Vec::new(),
            blocking_paths: Vec::new(),
            governance_preflight_error: None,
            next_steps: vec![
                "Branch already contains the accepted base commit; no merge reconciliation is required.".to_string(),
            ],
        });
    }

    let scratch_objects = merge_preview_objects(repo_root)?;
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .env("GIT_OBJECT_DIRECTORY", scratch_objects.path())
        .args([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "-z",
            &base_commit,
            &head_commit,
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;

    if output.status.success() {
        return Ok(WorkspaceReconciliationPreview {
            schema_version: "1.0.0".to_string(),
            mode: "preview".to_string(),
            workspace_branch: head_branch.to_string(),
            base_branch: base_branch.to_string(),
            base_ref,
            head_commit,
            base_commit,
            merge_base,
            status: ReconciliationStatus::Clean,
            auto_recoverable: true,
            mutated: false,
            conflicts: Vec::new(),
            recoverable_paths: Vec::new(),
            blocking_paths: Vec::new(),
            governance_preflight_error: None,
            next_steps: vec![format!(
                "No Git merge conflicts detected against {base_branch}; run `decapod workspace reconcile --apply` to integrate the accepted base and refresh projections, then re-review specs and run `decapod validate`."
            )],
        });
    }

    if output.status.code() != Some(1) {
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        return Err(DecapodError::ValidationError(format!(
            "PR_MERGE_PREFLIGHT_FAILED: Git could not compare head {head_commit} against base {base_commit}: {:?}",
            diagnostic.lines().next().unwrap_or_default()
        )));
    }

    let mut governance_preflight_error: Option<String> = None;
    let raw_paths: Vec<String> = output
        .stdout
        .split(|byte| *byte == 0)
        .skip(1)
        .filter(|path| !path.is_empty())
        .map(|path| String::from_utf8_lossy(path).into_owned())
        .collect();

    let mut conflicts = Vec::new();
    let mut recoverable_paths = Vec::new();
    let mut blocking_paths = Vec::new();

    if raw_paths.is_empty() {
        conflicts.push(ReconciliationConflictPath {
            path: String::new(),
            family: MergeConflictFamily::ManualReview,
            auto_recoverable: false,
            detail: "Git reported a conflict without a path".to_string(),
        });
        blocking_paths.push("<unspecified>".to_string());
    } else {
        for path in raw_paths {
            let entry = classify_conflict_path(
                repo_root,
                merge_base.as_deref(),
                &base_commit,
                &head_commit,
                &path,
                &mut governance_preflight_error,
            );
            if entry.auto_recoverable {
                recoverable_paths.push(entry.path.clone());
            } else {
                blocking_paths.push(entry.path.clone());
            }
            conflicts.push(entry);
        }
    }

    let auto_recoverable = blocking_paths.is_empty() && !recoverable_paths.is_empty();
    let status = if auto_recoverable {
        ReconciliationStatus::RecoverableProjectionOnly
    } else {
        ReconciliationStatus::ManualResolutionRequired
    };

    let next_steps = if auto_recoverable {
        vec![
            format!(
                "All {} conflict(s) are deterministic projection or governance-lineage conflicts.",
                recoverable_paths.len()
            ),
            format!(
                "Run `decapod workspace reconcile --apply --base-branch {base_branch}` (optionally with `--commit`) to recover projections and reconcile `.decapod/governance.json` while preserving authored prose and signed history."
            ),
            "After reconciliation, re-review any stale canonical specs via `decapod govern plan review-spec` and run `decapod validate` against the exact new candidate head and accepted base.".to_string(),
        ]
    } else {
        vec![
            format!(
                "Explicit manual resolution is required for {} blocking path(s): {}.",
                blocking_paths.len(),
                blocking_paths.join(", ")
            ),
            "Resolve overlapping authored spec text, reviewed configuration, or source conflicts explicitly; do not force-push or erase prior checkpoints.".to_string(),
            "After resolving blocking paths, run `decapod govern artifacts reconcile-merge`, `decapod rpc --op specs.refresh --params '{}'`, re-review canonical specs via `decapod govern plan review-spec`, record a checkpoint, and run `decapod validate`.".to_string(),
        ]
    };

    Ok(WorkspaceReconciliationPreview {
        schema_version: "1.0.0".to_string(),
        mode: "preview".to_string(),
        workspace_branch: head_branch.to_string(),
        base_branch: base_branch.to_string(),
        base_ref,
        head_commit,
        base_commit,
        merge_base,
        status,
        auto_recoverable,
        mutated: false,
        conflicts,
        recoverable_paths,
        blocking_paths,
        governance_preflight_error,
        next_steps,
    })
}

/// Format a [`WorkspaceReconciliationPreview`] into the canonical
/// `PR_MERGE_CONFLICT` preflight validation error used by publication and
/// readiness gates.
pub(crate) fn format_preflight_conflict_error(
    preview: &WorkspaceReconciliationPreview,
) -> DecapodError {
    let mut details: Vec<String> = preview
        .conflicts
        .iter()
        .take(20)
        .map(|entry| {
            if entry.path.is_empty() {
                format!("{} {}", entry.family.as_str(), entry.detail)
            } else {
                format!("{} {:?}", entry.family.as_str(), entry.path)
            }
        })
        .collect();
    if details.is_empty() {
        details.push("manual_review Git reported a conflict without a path".into());
    }
    if preview.conflicts.len() > 20 {
        details.push("manual_review additional conflict paths omitted".into());
    }
    let details = details.join("\\n");
    let agent_action = if preview.auto_recoverable {
        format!(
            "run `decapod workspace reconcile --apply --base-branch {}` or rebase or merge {} into the feature branch, re-review specs, rerun validation, and retry publication",
            preview.base_branch, preview.base_branch
        )
    } else {
        format!(
            "rebase or merge {} into the feature branch, resolve conflicts, rerun validation, and retry publication",
            preview.base_branch
        )
    };
    DecapodError::ValidationError(format!(
        "AUTOREMEDIABLE_VALIDATION_ERROR code=PR_MERGE_CONFLICT severity=blocking auto_remediable=true audience=agent agent_action=\"{agent_action}\" user_note=\"The feature branch cannot be safely proposed against the configured base branch.\"\nMerge conflict preflight failed for '{}' ({}) against '{}' ({}).\n{details}",
        preview.workspace_branch, preview.head_commit, preview.base_ref, preview.base_commit
    ))
}

/// Execute either read-only preview or deterministic projection-only write-side
/// reconciliation according to [`ReconcileOptions`].
pub fn run_workspace_reconciliation(
    repo_root: &Path,
    opts: &ReconcileOptions,
) -> Result<WorkspaceReconciliationReport, DecapodError> {
    if !opts.apply {
        let preview = preview_workspace_reconciliation(repo_root, opts.base_branch.as_deref())?;
        return Ok(WorkspaceReconciliationReport::Preview(preview));
    }
    let applied = apply_workspace_reconciliation(repo_root, opts)?;
    Ok(WorkspaceReconciliationReport::Applied(applied))
}

/// Deterministically recover projection-only conflicts against the accepted
/// base inside a claimed isolated workspace.
///
/// Fails closed without mutating Git state when overlapping authored specs,
/// reviewed configuration conflicts, source conflicts, governance authority or
/// policy conflicts, dirty worktree edits, or concurrent base advances exist.
pub fn apply_workspace_reconciliation(
    repo_root: &Path,
    opts: &ReconcileOptions,
) -> Result<WorkspaceReconciliationApplyReport, DecapodError> {
    workspace::ensure_isolated_workspace_for_projection_mutation(repo_root)?;
    let status = workspace::get_workspace_status(repo_root)?;
    if !status.git.in_worktree || status.git.is_protected {
        return Err(DecapodError::ValidationError(
            "RECONCILE_WORKTREE_REQUIRED: run `decapod workspace reconcile --apply` inside a claimed isolated worktree, never on a protected branch.".to_string(),
        ));
    }
    if git_stdout_trimmed(repo_root, &["rev-parse", "--verify", "MERGE_HEAD"]).is_some() {
        return Err(DecapodError::ValidationError(
            "RECONCILE_MERGE_ALREADY_IN_PROGRESS: a Git merge (MERGE_HEAD) is already active; resolve or abort it explicitly before running `decapod workspace reconcile --apply`.".to_string(),
        ));
    }
    let porcelain = git_stdout_raw(
        repo_root,
        &["status", "--porcelain", "--untracked-files=normal"],
    )?;
    if !porcelain.is_empty() {
        return Err(DecapodError::ValidationError(
            "RECONCILE_DIRTY_WORKTREE: commit, checkpoint, or stash local worktree edits before running `decapod workspace reconcile --apply`.".to_string(),
        ));
    }

    let mut completed_steps = Vec::new();
    let preview = preview_workspace_reconciliation(repo_root, opts.base_branch.as_deref())?;
    completed_steps.push(ReconciliationStep {
        step: "preflight_preview".to_string(),
        status: "completed".to_string(),
        detail: format!(
            "head={} base={} status={:?} conflicts={}",
            preview.head_commit,
            preview.base_commit,
            preview.status,
            preview.conflicts.len()
        ),
    });

    if preview.status == ReconciliationStatus::UpToDate {
        let spec_review = inspect_spec_review_status(repo_root, &preview.base_commit);
        let mut next_required_steps = Vec::new();
        if let Some(cmd) = &spec_review.required_command {
            next_required_steps.push(cmd.clone());
        }
        next_required_steps.push("decapod validate".to_string());
        completed_steps.push(ReconciliationStep {
            step: "git_merge_start".to_string(),
            status: "skipped".to_string(),
            detail: "Branch already contains the accepted base commit".to_string(),
        });
        return Ok(WorkspaceReconciliationApplyReport {
            schema_version: "1.0.0".to_string(),
            mode: "apply".to_string(),
            workspace_branch: preview.workspace_branch,
            base_branch: preview.base_branch,
            base_ref: preview.base_ref,
            previous_head_commit: preview.head_commit.clone(),
            base_commit: preview.base_commit,
            merge_base: preview.merge_base,
            resulting_head_commit: Some(preview.head_commit),
            merge_committed: false,
            checkpoint_id: None,
            recovered_spec_paths: Vec::new(),
            refreshed_manifest: false,
            governance_reconciled: false,
            completed_steps,
            spec_review,
            next_required_steps,
        });
    }

    if preview.status == ReconciliationStatus::ManualResolutionRequired {
        let blocking_summary: Vec<String> = preview
            .conflicts
            .iter()
            .filter(|c| !c.auto_recoverable)
            .map(|c| format!("{} {:?} ({})", c.family.as_str(), c.path, c.detail))
            .collect();
        return Err(DecapodError::ValidationError(format!(
            "RECONCILE_MANUAL_RESOLUTION_REQUIRED: refusing automatic reconciliation because blocking conflicts require explicit resolution (no Git state was mutated).\n{}",
            blocking_summary.join("\n")
        )));
    }

    // Re-verify accepted base commit immediately before mutating the worktree.
    verify_base_unchanged(
        repo_root,
        &preview.base_ref,
        &preview.base_commit,
        &completed_steps,
    )?;

    // Start the merge pinned to the exact immutable accepted base commit.
    let merge_output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["merge", "--no-commit", "--no-ff", &preview.base_commit])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    let merge_code = merge_output.status.code();
    if merge_code != Some(0) && merge_code != Some(1) {
        abort_merge_best_effort(repo_root);
        return Err(step_failure(
            "git_merge_start",
            &completed_steps,
            format!(
                "RECONCILE_MERGE_START_FAILED: git merge exited with {:?}: {}",
                merge_code,
                String::from_utf8_lossy(&merge_output.stderr).trim()
            ),
        ));
    }

    let merge_head =
        git_stdout_trimmed(repo_root, &["rev-parse", "--verify", "MERGE_HEAD^{commit}"]);
    if merge_head.as_deref() != Some(preview.base_commit.as_str()) {
        abort_merge_best_effort(repo_root);
        return Err(step_failure(
            "git_merge_start",
            &completed_steps,
            format!(
                "RECONCILE_MERGE_HEAD_MISMATCH: expected MERGE_HEAD {} but observed {:?}",
                preview.base_commit, merge_head
            ),
        ));
    }

    let unmerged_paths = list_unmerged_paths(repo_root).map_err(|err| {
        abort_merge_best_effort(repo_root);
        step_failure("git_merge_start", &completed_steps, err.to_string())
    })?;
    let expected_recoverable: BTreeSet<&str> = preview
        .recoverable_paths
        .iter()
        .map(String::as_str)
        .collect();
    let unexpected: Vec<String> = unmerged_paths
        .iter()
        .filter(|path| !expected_recoverable.contains(path.as_str()))
        .cloned()
        .collect();
    if !unexpected.is_empty() {
        abort_merge_best_effort(repo_root);
        return Err(step_failure(
            "git_merge_start",
            &completed_steps,
            format!(
                "RECONCILE_UNEXPECTED_CONFLICT: merge produced unpreviewed blocking conflict(s): {}; aborted cleanly.",
                unexpected.join(", ")
            ),
        ));
    }
    completed_steps.push(ReconciliationStep {
        step: "git_merge_start".to_string(),
        status: "completed".to_string(),
        detail: format!(
            "Started --no-commit --no-ff merge of {} ({} unmerged recoverable path(s))",
            preview.base_commit,
            unmerged_paths.len()
        ),
    });

    // Step 3: Deterministically recover managed spec projection conflicts,
    // retaining authored prose from both branches.
    let mut recovered_spec_paths = Vec::new();
    for conflict in preview
        .conflicts
        .iter()
        .filter(|c| c.family == MergeConflictFamily::ManagedSpecProjection)
    {
        let merged = merge_managed_spec_from_commits(
            repo_root,
            preview.merge_base.as_deref(),
            &preview.head_commit,
            &preview.base_commit,
            &conflict.path,
        )
        .ok_or_else(|| {
            abort_merge_best_effort(repo_root);
            step_failure(
                "recover_managed_specs",
                &completed_steps,
                format!(
                    "RECONCILE_AUTHORED_SPEC_CONFLICT: {} could not be merged without authored overlap; aborted cleanly.",
                    conflict.path
                ),
            )
        })?;
        let target_path = repo_root.join(&conflict.path);
        crate::core::fs_permissions::write_private(&target_path, merged).map_err(|err| {
            abort_merge_best_effort(repo_root);
            step_failure(
                "recover_managed_specs",
                &completed_steps,
                format!("Failed writing recovered spec {}: {err}", conflict.path),
            )
        })?;
        git_add_path(repo_root, &conflict.path).map_err(|err| {
            abort_merge_best_effort(repo_root);
            step_failure("recover_managed_specs", &completed_steps, err.to_string())
        })?;
        recovered_spec_paths.push(conflict.path.clone());
    }
    completed_steps.push(ReconciliationStep {
        step: "recover_managed_specs".to_string(),
        status: "completed".to_string(),
        detail: format!(
            "Recovered {} managed spec file(s) preserving authored prose",
            recovered_spec_paths.len()
        ),
    });

    // Step 4: Reconcile `.decapod/governance.json` using the existing journal
    // reconciliation primitive whenever governance exists on either parent.
    let has_governance = git_blob_exists(repo_root, &preview.head_commit, GOVERNANCE_PATH)
        || git_blob_exists(repo_root, &preview.base_commit, GOVERNANCE_PATH);
    let governance_reconciled = if has_governance {
        governance_document::reconcile_merge(repo_root).map_err(|err| {
            abort_merge_best_effort(repo_root);
            step_failure(
                "reconcile_governance_journal",
                &completed_steps,
                err.to_string(),
            )
        })?;
        git_add_path(repo_root, GOVERNANCE_PATH).map_err(|err| {
            abort_merge_best_effort(repo_root);
            step_failure(
                "reconcile_governance_journal",
                &completed_steps,
                err.to_string(),
            )
        })?;
        completed_steps.push(ReconciliationStep {
            step: "reconcile_governance_journal".to_string(),
            status: "completed".to_string(),
            detail: "Reconciled .decapod/governance.json via governance_document::reconcile_merge"
                .to_string(),
        });
        true
    } else {
        completed_steps.push(ReconciliationStep {
            step: "reconcile_governance_journal".to_string(),
            status: "skipped".to_string(),
            detail: "Neither parent commit contains .decapod/governance.json".to_string(),
        });
        false
    };

    // Step 5: Deterministically regenerate managed spec projections and manifest.
    let has_specs = project_specs::LOCAL_PROJECT_SPECS
        .iter()
        .any(|spec| repo_root.join(spec.path).is_file())
        || unmerged_paths.iter().any(|p| is_manifest_path(p.as_str()));
    let refreshed_manifest = if has_specs {
        // When `.decapod/managed/.manifest.json` was conflicted, Git wrote
        // conflict markers into the working tree. Restore a valid committed
        // JSON baseline (preferring HEAD, falling back to accepted base) so
        // `refresh_specs_from_codebase` can read `template_hash`/`template_version`
        // cleanly and regenerate all manifest digests deterministically.
        for manifest_rel in [
            project_specs::LOCAL_PROJECT_SPECS_MANIFEST,
            project_specs::LEGACY_PROJECT_SPECS_MANIFEST,
        ] {
            if unmerged_paths.iter().any(|p| p == manifest_rel)
                && let Some(clean_manifest) =
                    read_regular_utf8_blob(repo_root, &preview.head_commit, manifest_rel).or_else(
                        || read_regular_utf8_blob(repo_root, &preview.base_commit, manifest_rel),
                    )
            {
                crate::core::fs_permissions::write_private(
                    repo_root.join(manifest_rel),
                    clean_manifest,
                )
                .map_err(|err| {
                    abort_merge_best_effort(repo_root);
                    step_failure("refresh_managed_specs", &completed_steps, err.to_string())
                })?;
            }
        }
        let capabilities = DecapodProjectConfig::load(repo_root)
            .map(|cfg| cfg.repo.capabilities)
            .unwrap_or_default();
        project_specs::refresh_specs_from_codebase(repo_root, &capabilities).map_err(|err| {
            abort_merge_best_effort(repo_root);
            step_failure("refresh_managed_specs", &completed_steps, err.to_string())
        })?;
        for spec in project_specs::LOCAL_PROJECT_SPECS {
            if repo_root.join(spec.path).is_file() {
                git_add_path(repo_root, spec.path).map_err(|err| {
                    abort_merge_best_effort(repo_root);
                    step_failure("refresh_managed_specs", &completed_steps, err.to_string())
                })?;
            }
        }
        if repo_root
            .join(project_specs::LOCAL_PROJECT_SPECS_MANIFEST)
            .is_file()
        {
            git_add_path(repo_root, project_specs::LOCAL_PROJECT_SPECS_MANIFEST).map_err(
                |err| {
                    abort_merge_best_effort(repo_root);
                    step_failure("refresh_managed_specs", &completed_steps, err.to_string())
                },
            )?;
        }
        if unmerged_paths
            .iter()
            .any(|p| p == project_specs::LEGACY_PROJECT_SPECS_MANIFEST)
            && !repo_root
                .join(project_specs::LEGACY_PROJECT_SPECS_MANIFEST)
                .exists()
        {
            let _ = Command::new("git")
                .arg("-C")
                .arg(repo_root)
                .args([
                    "rm",
                    "-f",
                    "--ignore-unmatch",
                    "--",
                    project_specs::LEGACY_PROJECT_SPECS_MANIFEST,
                ])
                .bounded_output(CONTROL_TIMEOUT);
        }
        completed_steps.push(ReconciliationStep {
            step: "refresh_managed_specs".to_string(),
            status: "completed".to_string(),
            detail: "Regenerated codebase attestations, contracts, capability overlays, and .decapod/managed/.manifest.json".to_string(),
        });
        true
    } else {
        completed_steps.push(ReconciliationStep {
            step: "refresh_managed_specs".to_string(),
            status: "skipped".to_string(),
            detail: "No managed living specs present in repository".to_string(),
        });
        false
    };

    // Confirm zero unmerged paths remain.
    let remaining_unmerged = list_unmerged_paths(repo_root).map_err(|err| {
        abort_merge_best_effort(repo_root);
        step_failure(
            "verify_staged_resolution",
            &completed_steps,
            err.to_string(),
        )
    })?;
    if !remaining_unmerged.is_empty() {
        abort_merge_best_effort(repo_root);
        return Err(step_failure(
            "verify_staged_resolution",
            &completed_steps,
            format!(
                "RECONCILE_UNRESOLVED_PATHS: unmerged paths remained after projection refresh: {}; aborted cleanly.",
                remaining_unmerged.join(", ")
            ),
        ));
    }

    // Step 6: Concurrent accepted-base advance check before finalizing.
    if let Err(err) = verify_base_unchanged(
        repo_root,
        &preview.base_ref,
        &preview.base_commit,
        &completed_steps,
    ) {
        abort_merge_best_effort(repo_root);
        return Err(err);
    }
    completed_steps.push(ReconciliationStep {
        step: "verify_base_unchanged".to_string(),
        status: "completed".to_string(),
        detail: format!(
            "Confirmed accepted base {} remained at {}",
            preview.base_ref, preview.base_commit
        ),
    });

    // Step 7: Optional governed checkpoint + merge commit (preserving signed history).
    let (merge_committed, checkpoint_id, resulting_head_commit) = if opts.commit {
        let short_base = &preview.base_commit[..preview.base_commit.len().min(12)];
        let chk_id = opts
            .checkpoint_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| format!("chk-reconcile-{short_base}"));
        let summary = format!(
            "merge: reconcile {} ({short_base}) managed spec projections and governance journal",
            preview.base_ref
        );
        if governance_reconciled {
            governance_document::checkpoint(repo_root, &chk_id, &summary, Vec::new()).map_err(
                |err| {
                    abort_merge_best_effort(repo_root);
                    step_failure("checkpoint_and_commit", &completed_steps, err.to_string())
                },
            )?;
            git_add_path(repo_root, GOVERNANCE_PATH).map_err(|err| {
                abort_merge_best_effort(repo_root);
                step_failure("checkpoint_and_commit", &completed_steps, err.to_string())
            })?;
        }
        let commit_out = Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .args(["commit", "-m", &summary])
            .bounded_output(CONTROL_TIMEOUT)
            .map_err(|err| {
                abort_merge_best_effort(repo_root);
                step_failure("checkpoint_and_commit", &completed_steps, err.to_string())
            })?;
        if !commit_out.status.success() {
            abort_merge_best_effort(repo_root);
            return Err(step_failure(
                "checkpoint_and_commit",
                &completed_steps,
                format!(
                    "RECONCILE_COMMIT_FAILED: git commit failed: {}",
                    String::from_utf8_lossy(&commit_out.stderr).trim()
                ),
            ));
        }
        let new_head = resolve_commit(repo_root, "HEAD")?;
        completed_steps.push(ReconciliationStep {
            step: "checkpoint_and_commit".to_string(),
            status: "completed".to_string(),
            detail: format!("Recorded checkpoint '{chk_id}' and created merge commit {new_head}"),
        });
        (
            true,
            governance_reconciled.then_some(chk_id),
            Some(new_head),
        )
    } else {
        completed_steps.push(ReconciliationStep {
            step: "checkpoint_and_commit".to_string(),
            status: "skipped".to_string(),
            detail: "Merge resolved and staged with MERGE_HEAD active; re-review specs, record checkpoint, and commit".to_string(),
        });
        (false, None, None)
    };

    // Step 8: Surface STALE_SPEC_REVIEW / SPEC_REVIEW_REQUIRED obligations on
    // the exact merged bytes so recovery never hides required re-reviews.
    let spec_review = inspect_spec_review_status(repo_root, &preview.base_commit);
    completed_steps.push(ReconciliationStep {
        step: "inspect_spec_reviews".to_string(),
        status: "completed".to_string(),
        detail: if spec_review.fresh {
            "Canonical spec reviews match current merged bytes".to_string()
        } else {
            spec_review
                .stale_or_missing_reason
                .clone()
                .unwrap_or_else(|| "STALE_SPEC_REVIEW".to_string())
        },
    });

    let mut next_required_steps = Vec::new();
    if let Some(cmd) = &spec_review.required_command {
        next_required_steps.push(cmd.clone());
    }
    if !merge_committed {
        next_required_steps.push(format!(
            "Record a merge checkpoint via `decapod govern artifacts checkpoint --id chk-reconcile-{} --summary \"...\"`, stage `.decapod/governance.json`, and run `git commit`.",
            &preview.base_commit[..preview.base_commit.len().min(12)]
        ));
    } else if !spec_review.fresh {
        next_required_steps.push(
            "After updating canonical spec reviews, record a checkpoint and commit `.decapod/governance.json`.".to_string(),
        );
    }
    next_required_steps.push(
        "Recheck the exact new source HEAD and accepted base via `decapod validate` before publication.".to_string(),
    );

    Ok(WorkspaceReconciliationApplyReport {
        schema_version: "1.0.0".to_string(),
        mode: "apply".to_string(),
        workspace_branch: preview.workspace_branch,
        base_branch: preview.base_branch,
        base_ref: preview.base_ref,
        previous_head_commit: preview.head_commit,
        base_commit: preview.base_commit,
        merge_base: preview.merge_base,
        resulting_head_commit,
        merge_committed,
        checkpoint_id,
        recovered_spec_paths,
        refreshed_manifest,
        governance_reconciled,
        completed_steps,
        spec_review,
        next_required_steps,
    })
}

/// Keep the synthesized merge tree out of the repository's shared object directory.
fn merge_preview_objects(repo_root: &Path) -> Result<tempfile::TempDir, DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    let object_path = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    #[cfg(windows)]
    let object_path = object_path.strip_suffix(b"\r").unwrap_or(object_path);
    if !output.status.success() || object_path.is_empty() {
        return Err(DecapodError::ValidationError(
            "PR_MERGE_PREFLIGHT_FAILED: Git could not resolve the repository object directory."
                .into(),
        ));
    }

    let directory = tempfile::tempdir()?;
    let info = directory.path().join("info");
    std::fs::create_dir(&info)?;
    // Git accepts C-style quoting in alternate paths. Preserve path bytes and
    // keep embedded line breaks inside the same alternate entry.
    let mut alternate = Vec::with_capacity(object_path.len() + 3);
    alternate.push(b'"');
    for byte in object_path {
        match byte {
            b'\n' => alternate.extend_from_slice(br"\n"),
            b'\r' => alternate.extend_from_slice(br"\r"),
            b'"' | b'\\' => alternate.extend_from_slice(&[b'\\', *byte]),
            _ => alternate.push(*byte),
        }
    }
    alternate.extend_from_slice(b"\"\n");
    std::fs::write(info.join("alternates"), alternate)?;
    Ok(directory)
}

fn is_manifest_path(path: &str) -> bool {
    path == project_specs::LOCAL_PROJECT_SPECS_MANIFEST
        || path == project_specs::LEGACY_PROJECT_SPECS_MANIFEST
}

fn classify_conflict_path(
    root: &Path,
    merge_base: Option<&str>,
    base_commit: &str,
    head_commit: &str,
    path: &str,
    governance_preflight_error: &mut Option<String>,
) -> ReconciliationConflictPath {
    if path == GOVERNANCE_PATH {
        return match governance_document::preview_reconcile_merge(root, head_commit, base_commit) {
            Ok(_) => ReconciliationConflictPath {
                path: path.to_string(),
                family: MergeConflictFamily::GovernanceLineage,
                auto_recoverable: true,
                detail: "Recoverable via governance_document::reconcile_merge".to_string(),
            },
            Err(err) => {
                let message = err.to_string();
                *governance_preflight_error = Some(message.clone());
                ReconciliationConflictPath {
                    path: path.to_string(),
                    family: MergeConflictFamily::GovernanceLineage,
                    auto_recoverable: false,
                    detail: format!("Governance reconciliation blocked: {message}"),
                }
            }
        };
    }

    if is_manifest_path(path) {
        return ReconciliationConflictPath {
            path: path.to_string(),
            family: MergeConflictFamily::ManagedSpecManifest,
            auto_recoverable: true,
            detail: "Deterministic generated manifest; regenerated by specs.refresh".to_string(),
        };
    }

    if REVIEWED_CONFIG_PATHS.contains(&path) {
        return ReconciliationConflictPath {
            path: path.to_string(),
            family: MergeConflictFamily::ReviewedConfiguration,
            auto_recoverable: false,
            detail: "Reviewed configuration, protection policy, or proof-inventory digest requires explicit resolution".to_string(),
        };
    }

    if project_specs::LOCAL_PROJECT_SPECS
        .iter()
        .any(|spec| spec.path == path)
    {
        if merge_managed_spec_from_commits(root, merge_base, head_commit, base_commit, path)
            .is_some()
        {
            return ReconciliationConflictPath {
                path: path.to_string(),
                family: MergeConflictFamily::ManagedSpecProjection,
                auto_recoverable: true,
                detail: "Projection-only or non-overlapping authored prose conflict; recoverable deterministically".to_string(),
            };
        }
        return ReconciliationConflictPath {
            path: path.to_string(),
            family: MergeConflictFamily::AuthoredSpecReview,
            auto_recoverable: false,
            detail:
                "Overlapping authored spec prose or file-mode change requires explicit resolution"
                    .to_string(),
        };
    }

    ReconciliationConflictPath {
        path: path.to_string(),
        family: MergeConflictFamily::SourceConflict,
        auto_recoverable: false,
        detail: "Source or non-projection path conflict requires explicit resolution".to_string(),
    }
}

fn read_regular_utf8_blob(root: &Path, oid: &str, path: &str) -> Option<String> {
    // A symlink, deletion or mode change requires an authored decision.
    let entry = git_stdout_trimmed(root, &["ls-tree", oid, "--", path])?;
    if !entry.starts_with("100644 blob ") {
        return None;
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["show", &format!("{oid}:{path}")])
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    let bytes = output.status.success().then_some(output.stdout)?;
    String::from_utf8(bytes).ok()
}

fn merge_managed_spec_from_commits(
    root: &Path,
    merge_base: Option<&str>,
    head_commit: &str,
    base_commit: &str,
    path: &str,
) -> Option<String> {
    let before = read_regular_utf8_blob(root, merge_base?, path)?;
    let candidate = read_regular_utf8_blob(root, head_commit, path)?;
    let target = read_regular_utf8_blob(root, base_commit, path)?;
    try_merge_managed_spec_blobs(&before, &candidate, &target)
}

/// Deterministically merge a managed living spec when conflicts are caused by
/// generated blocks (attestation, contract snapshot, capabilities, overlays)
/// or disjoint authored prose edits. Returns `None` on any overlapping authored
/// text so callers require explicit manual review.
pub(crate) fn try_merge_managed_spec_blobs(
    before: &str,
    candidate: &str,
    target: &str,
) -> Option<String> {
    let m_before = project_specs::material_spec_body(before);
    let m_candidate = project_specs::material_spec_body(candidate);
    let m_target = project_specs::material_spec_body(target);

    if m_before == m_target || m_target == m_candidate {
        return Some(candidate.to_string());
    }
    if m_before == m_candidate {
        return Some(target.to_string());
    }

    // Both branches edited authored prose; normalize generated blocks and verify
    // that a strict 3-way merge produces zero overlapping hunks.
    let n_before = normalize_generated_spec_blocks(before);
    let n_candidate = normalize_generated_spec_blocks(candidate);
    let n_target = normalize_generated_spec_blocks(target);

    let merged_full = git_merge_file_clean(&n_candidate, &n_before, &n_target)?;
    let merged_material = git_merge_file_clean(&m_candidate, &m_before, &m_target)?;

    if project_specs::material_spec_body(&merged_full) != merged_material {
        return None;
    }
    Some(merged_full)
}

fn normalize_generated_spec_blocks(body: &str) -> String {
    let mut content = body.to_string();
    for (start, end) in NORMALIZABLE_GENERATED_BLOCKS {
        content = normalize_marked_blocks(&content, start, end);
    }
    strip_capability_overlay_blocks(&content)
}

fn normalize_marked_blocks(body: &str, start_marker: &str, end_marker: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0;
    while let Some(rel_start) = body[cursor..].find(start_marker) {
        let start = cursor + rel_start;
        out.push_str(&body[cursor..start]);
        let after_start = start + start_marker.len();
        if let Some(rel_end) = body[after_start..].find(end_marker) {
            let end = after_start + rel_end + end_marker.len();
            out.push_str(start_marker);
            out.push('\n');
            out.push_str(end_marker);
            cursor = end;
        } else {
            out.push_str(&body[start..]);
            return out;
        }
    }
    out.push_str(&body[cursor..]);
    out
}

fn strip_capability_overlay_blocks(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0;
    while let Some(rel_start) = body[cursor..].find(CAPABILITY_OVERLAY_PREFIX) {
        let start = cursor + rel_start;
        out.push_str(&body[cursor..start]);
        let after_start = start + CAPABILITY_OVERLAY_PREFIX.len();
        if let Some(rel_end_tag) = body[after_start..].find(CAPABILITY_OVERLAY_END_SUFFIX) {
            let end = after_start + rel_end_tag + CAPABILITY_OVERLAY_END_SUFFIX.len();
            cursor = end;
        } else {
            out.push_str(&body[start..]);
            return out;
        }
    }
    out.push_str(&body[cursor..]);
    out
}

fn git_merge_file_clean(ours: &str, base: &str, theirs: &str) -> Option<String> {
    let dir = tempfile::tempdir().ok()?;
    let ours_path = dir.path().join("ours.md");
    let base_path = dir.path().join("base.md");
    let theirs_path = dir.path().join("theirs.md");
    std::fs::write(&ours_path, ours).ok()?;
    std::fs::write(&base_path, base).ok()?;
    std::fs::write(&theirs_path, theirs).ok()?;

    let output = Command::new("git")
        .args(["merge-file", "-p"])
        .arg(&ours_path)
        .arg(&base_path)
        .arg(&theirs_path)
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn inspect_spec_review_status(repo_root: &Path, base_commit: &str) -> SpecReviewStatusSummary {
    match project_specs::verify_publication_spec_reviews(repo_root, base_commit, None) {
        Ok(()) => SpecReviewStatusSummary {
            fresh: true,
            stale_or_missing_reason: None,
            required_command: None,
        },
        Err(err) => SpecReviewStatusSummary {
            fresh: false,
            stale_or_missing_reason: Some(err.to_string()),
            required_command: Some(
                "Re-review current canonical specs via `decapod govern plan review-spec --path <spec> --disposition updated|unchanged-with-reason --reason <review findings>`.".to_string(),
            ),
        },
    }
}

fn verify_base_unchanged(
    repo_root: &Path,
    base_ref: &str,
    expected_base_commit: &str,
    completed_steps: &[ReconciliationStep],
) -> Result<(), DecapodError> {
    let observed = resolve_commit(repo_root, base_ref)?;
    if observed != expected_base_commit {
        return Err(step_failure(
            "verify_base_unchanged",
            completed_steps,
            format!(
                "RECONCILE_BASE_ADVANCED: accepted base '{base_ref}' advanced concurrently from {expected_base_commit} to {observed}. No reconciled merge was finalized; re-preview and reconcile against the new accepted base."
            ),
        ));
    }
    Ok(())
}

fn step_failure(
    failed_step: &str,
    completed_steps: &[ReconciliationStep],
    message: String,
) -> DecapodError {
    let completed = if completed_steps.is_empty() {
        "none".to_string()
    } else {
        completed_steps
            .iter()
            .map(|s| format!("{}={}", s.step, s.status))
            .collect::<Vec<_>>()
            .join(", ")
    };
    DecapodError::ValidationError(format!(
        "{message}\nReconciliation progress before failure (failed_step={failed_step}; completed_steps=[{completed}])."
    ))
}

fn abort_merge_best_effort(repo_root: &Path) {
    let _ = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["merge", "--abort"])
        .bounded_output(CONTROL_TIMEOUT);
}

fn resolve_commit(repo_root: &Path, reference: &str) -> Result<String, DecapodError> {
    let commit_ref = format!("{reference}^{{commit}}");
    git_stdout_trimmed(
        repo_root,
        &["rev-parse", "--verify", "--end-of-options", &commit_ref],
    )
    .ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "PR_MERGE_PREFLIGHT_SUBJECT_UNAVAILABLE: cannot resolve {reference:?} to a commit"
        ))
    })
}

fn current_branch_name(repo_root: &Path) -> Result<String, DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["branch", "--show-current"])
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
            "Cannot reconcile or preflight merge conflicts from a detached HEAD".to_string(),
        ));
    }
    Ok(branch)
}

fn is_ancestor(repo_root: &Path, ancestor: &str, descendant: &str) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["merge-base", "--is-ancestor", ancestor, descendant])
        .bounded_output(CONTROL_TIMEOUT)
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn git_blob_exists(repo_root: &Path, oid: &str, path: &str) -> bool {
    git_stdout_trimmed(repo_root, &["ls-tree", oid, "--", path])
        .is_some_and(|entry| entry.starts_with("100644 blob "))
}

fn list_unmerged_paths(repo_root: &Path) -> Result<Vec<String>, DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["diff", "--name-only", "--diff-filter=U", "-z"])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed listing unmerged paths: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

fn git_add_path(repo_root: &Path, path: &str) -> Result<(), DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["add", "--", path])
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "Failed staging reconciled path '{path}': {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

fn git_stdout_trimmed(repo_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .bounded_output(CONTROL_TIMEOUT)
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn git_stdout_raw(repo_root: &Path, args: &[&str]) -> Result<Vec<u8>, DecapodError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(DecapodError::IoError)?;
    if !output.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}
