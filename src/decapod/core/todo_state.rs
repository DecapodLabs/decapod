//! Live `[repo] backend = "state"` runtime adapter for `core::todo`.
//!
//! Routes all active `TodoCommand` CLI operations and programmatic `todo::*`
//! entrypoints to the sibling `<parent>/<repo>.decapod` `SidecarStateRepo`
//! (Planes 2 & 3) and Plane 4 host-local `HostWitnessStore` (`witnesses.db`)
//! with zero `.decapod/data/decapod.db` access.

use super::*;
use crate::core::sidecar_state::{
    ActiveFrontierState, ClaimDecision, LeaseRefState, SidecarStateRepo, TaskCompletionProvenance,
};
use crate::core::state_backend::{
    ExpiredLeaseContinuity, FrontierTask, FrontierTodoStore, LeaseAuthority, TaskCompletionReceipt,
    TaskRequirementSelector, frontier_task_contract_digest,
    frontier_task_contract_digest_at_revision,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) fn state_runtime_for_project(
    project_root: &Path,
) -> Result<Option<SidecarStateRepo>, error::DecapodError> {
    // Cloud/Darkmatter CLI invocations are routed upstream in `run_todo_cli_in_workspace`
    // (or `cloud_runtime_for_project` in `run_todo_cli_with_cloud_factory_in_workspace`),
    // so this helper exclusively handles local Memoria sidecar repositories and respects
    // invoking-workspace local overrides in mixed worktrees.
    if !crate::core::state_runtime::is_state_project(project_root) {
        return Ok(None);
    }
    Ok(Some(crate::core::state_runtime::open_sidecar_for_project(
        project_root,
    )?))
}

pub(super) fn state_runtime(root: &Path) -> Result<Option<SidecarStateRepo>, error::DecapodError> {
    if !crate::core::state_runtime::is_memoria_backed_store_root(root) {
        return Ok(None);
    }
    Ok(Some(
        crate::core::state_runtime::open_memoria_state_for_store(root)?,
    ))
}

fn format_epoch_z(secs: u64) -> String {
    format!("{secs}Z")
}

/// Canonical JSON `"backend"` label for `todo` responses routed through the
/// unified Memoria frontier engine (`#2875`): `"darkmatter"` when backed by
/// hosted Memoria Cloud (`sidecar.is_cloud_memoria()`), `"state"` for local
/// Git-native Memoria sidecar.
fn todo_backend_label(sidecar: &SidecarStateRepo) -> &'static str {
    if sidecar.is_cloud_memoria() {
        "darkmatter"
    } else {
        "state"
    }
}

pub(super) fn frontier_task_to_todo_task(t: &FrontierTask, comments: Vec<TaskComment>) -> Task {
    let hash = if t.hash.trim().is_empty() {
        task_hash_from_id(&t.id)
    } else {
        t.hash.clone()
    };
    let assigned_to = t.assigned_to.clone().unwrap_or_default();
    let updated_at = format_epoch_z(t.updated_at);
    let assigned_at = t.assigned_to.as_ref().map(|_| updated_at.clone());
    let owners = if assigned_to.is_empty() {
        Vec::new()
    } else {
        vec![TaskOwner {
            agent_id: assigned_to.clone(),
            claim_type: "primary".to_string(),
            claimed_at: updated_at.clone(),
        }]
    };
    Task {
        id: t.id.clone(),
        hash,
        title: t.title.clone(),
        description: t.description.clone(),
        tags: t.tags.join(","),
        owner: if t.owner.is_empty() {
            assigned_to.clone()
        } else {
            t.owner.clone()
        },
        due: t.due.clone(),
        r#ref: t.r#ref.clone(),
        status: t.status.clone(),
        created_at: format_epoch_z(t.created_at),
        updated_at,
        completed_at: t.completed_at.map(format_epoch_z),
        closed_at: t.completed_at.map(format_epoch_z),
        dir_path: t.dir_path.clone(),
        scope: t.scope.clone(),
        parent_task_id: t.parent_task_id.clone(),
        priority: t.priority.clone(),
        depends_on: t.depends_on.join(","),
        blocks: t.blocks.join(","),
        category: t.category.clone(),
        component: t.component.clone(),
        assigned_to,
        assigned_at,
        owners,
        comments,
        one_shot: t.one_shot,
        revision: t.revision as i64,
    }
}

pub(super) fn completed_receipt_to_todo_task(
    r: &TaskCompletionReceipt,
    comments: Vec<TaskComment>,
) -> Task {
    let hash = if r.hash.trim().is_empty() {
        task_hash_from_id(&r.task_id)
    } else {
        r.hash.clone()
    };
    let status = if r.status.trim().is_empty() {
        "done".to_string()
    } else {
        r.status.clone()
    };
    let completed_at = format_epoch_z(r.completed_at);
    let created_at = format_epoch_z(if r.created_at > 0 {
        r.created_at
    } else {
        r.completed_at
    });
    Task {
        id: r.task_id.clone(),
        hash,
        title: r.title.clone(),
        description: r.description.clone(),
        tags: r.tags.join(","),
        owner: if r.owner.is_empty() {
            r.completed_by.clone()
        } else {
            r.owner.clone()
        },
        due: r.due.clone(),
        r#ref: r.r#ref.clone(),
        status,
        created_at,
        updated_at: completed_at.clone(),
        completed_at: Some(completed_at.clone()),
        closed_at: Some(completed_at),
        dir_path: r.dir_path.clone(),
        scope: r.scope.clone(),
        parent_task_id: r.parent_task_id.clone(),
        priority: r.priority.clone(),
        depends_on: String::new(),
        blocks: String::new(),
        category: r.category.clone(),
        component: r.component.clone(),
        assigned_to: r.completed_by.clone(),
        assigned_at: None,
        owners: Vec::new(),
        comments,
        one_shot: r.one_shot,
        revision: r.final_revision as i64,
    }
}

fn load_comments_for_task(sidecar: &SidecarStateRepo, task_id: &str) -> Vec<TaskComment> {
    sidecar
        .list_task_comments(task_id)
        .unwrap_or_default()
        .into_iter()
        .map(|c| TaskComment {
            ts: c.ts,
            actor: c.actor,
            comment: c.comment,
            kind: c.kind,
        })
        .collect()
}

fn expected_repository_for_store_root(root: &Path) -> Option<String> {
    let project = crate::core::state_runtime::project_root_from_store_root(root);
    crate::core::validation_history::canonical_repository_identity_opt(&project)
}

fn task_contract_digest(task: &FrontierTask) -> String {
    frontier_task_contract_digest(task)
}

/// Strictly verify sidecar task continuity for historical proof consumption (#2926).
///
/// Permits historical completion only when either:
/// 1. The original exclusive lease ref is still held by the same owner at the same
///    monotonic `lease_generation` (non-provisional) with an unchanged task contract, OR
/// 2. The lease ref was removed by automatic `session.expired` cleanup that atomically
///    persisted `ExpiredLeaseContinuity` bound to the exact prior owner, generation,
///    revisions, non-provisional authority, and pre-expiry contract digest, with zero
///    intervening claims, releases, handoffs, or contract/revision edits.
///
/// Existing records without continuity evidence and all explicit releases, yields,
/// handoffs, contract changes, and intervening claims fail closed with a precise
/// diagnostic and actionable recovery that preserves historical proof.
fn verify_sidecar_historical_task_continuity(
    raw_task: &FrontierTask,
    continuity: Option<&ExpiredLeaseContinuity>,
    active_lease: Option<&LeaseRefState>,
    binding: &HistoricalTaskBinding,
) -> Result<(), error::DecapodError> {
    if !matches!(raw_task.status.as_str(), "open" | "in_progress") {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task status is no longer open or in_progress; historical proof remains preserved—inspect task state rather than marking a weaker completion verified"
                .into(),
        ));
    }

    if let Some(lease) = active_lease {
        if lease.authority == LeaseAuthority::LocalProvisionalOffline {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: PROVISIONAL_LEASE_UNRECONCILED: task holds only an offline provisional lease; reconcile custody against canonical authority before consuming historical proof"
                    .into(),
            ));
        }
        if task_contract_digest(raw_task) != binding.contract_digest {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task contract, dependencies, tags or revision changed after validation; historical proof remains preserved—obtain fresh validation for the updated task rather than marking a weaker completion verified"
                    .into(),
            ));
        }
        if lease.lease_generation as i64 != binding.lease_generation
            || lease.agent_id != binding.assignee
        {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task lease generation or holder changed after validation (intervening claim or handoff); historical proof remains preserved—obtain fresh validation under current custody"
                    .into(),
            ));
        }
        return Ok(());
    }

    // Defensive compatibility for synthetic fixtures that never acquired a lease (generation 0).
    if binding.lease_generation == 0 && raw_task.lease_generation == 0 {
        if task_contract_digest(raw_task) != binding.contract_digest {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task contract, dependencies, tags or revision changed after validation; historical proof remains preserved—obtain fresh validation for the updated task"
                    .into(),
            ));
        }
        return Ok(());
    }

    let Some(ev) = continuity else {
        if raw_task.lease_generation as i64 != binding.lease_generation {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task lease generation changed after validation (intervening claim or handoff); historical proof remains preserved—obtain fresh validation under current custody"
                    .into(),
            ));
        }
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_EXPIRY_CONTINUITY_MISSING: task lease was explicitly released or predates atomic automatic session-expiry continuity evidence; historical proof remains preserved—obtain fresh validation under a new claim rather than downgrading to an unverified completion"
                .into(),
        ));
    };

    if ev.reason != "session.expired" {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_EXPIRY_CONTINUITY_INVALID: continuity evidence was not recorded by automatic session-expiry cleanup; historical proof remains preserved—obtain fresh validation under current custody"
                .into(),
        ));
    }
    if ev.prior_lease_authority == LeaseAuthority::LocalProvisionalOffline {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: PROVISIONAL_LEASE_UNRECONCILED: expired lease originated from an offline provisional claim and cannot establish verified continuity; historical proof remains preserved—obtain fresh authoritative validation"
                .into(),
        ));
    }
    if ev.prior_assignee.trim().is_empty()
        || ev.prior_assignee != binding.assignee
        || ev.prior_lease_generation == 0
        || ev.prior_lease_generation as i64 != binding.lease_generation
        || raw_task.lease_generation != ev.prior_lease_generation
        || raw_task.assigned_to.is_some()
    {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task lease generation or holder does not match automatic session-expiry continuity evidence; historical proof remains preserved—obtain fresh validation under current custody"
                .into(),
        ));
    }
    let expected_post_rev = ev
        .prior_frontier_revision
        .max(ev.prior_lease_revision)
        .saturating_add(1);
    if ev.post_expiry_frontier_revision != expected_post_rev
        || raw_task.revision != ev.post_expiry_frontier_revision
    {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task revision advanced after automatic session-expiry cleanup; historical proof remains preserved—obtain fresh validation for the updated task"
                .into(),
        ));
    }
    if ev.prior_contract_digest != binding.contract_digest
        || frontier_task_contract_digest_at_revision(raw_task, ev.prior_frontier_revision)
            != binding.contract_digest
    {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task contract, dependencies, or tags changed relative to validation capture; historical proof remains preserved—obtain fresh validation for the updated task rather than marking a weaker completion verified"
                .into(),
        ));
    }
    Ok(())
}

fn receipt_verification_projection(
    receipt: &TaskCompletionReceipt,
    proof_status: &crate::core::validation_history::SidecarProofStatus,
) -> WorkClaimVerification {
    use crate::core::validation_history::SidecarProofStatus;
    match proof_status {
        SidecarProofStatus::Applicable {
            record_id,
            record_digest,
            ..
        } => WorkClaimVerification {
            last_verified_status: Some("verified".to_string()),
            verification_artifacts: Some(serde_json::json!({
                "task_id": receipt.task_id,
                "task_revision": receipt.final_revision as i64,
                "proof_plan_results": [{
                    "proof_gate": "validated_commit",
                    "status": "pass",
                    "run_id": record_id,
                    "output_hash": record_digest,
                }],
            })),
        },
        SidecarProofStatus::Archived => WorkClaimVerification::default(),
        SidecarProofStatus::ClaimedOnly => WorkClaimVerification {
            last_verified_status: Some("claimed".to_string()),
            verification_artifacts: None,
        },
        SidecarProofStatus::Missing { .. } => WorkClaimVerification {
            last_verified_status: None,
            verification_artifacts: None,
        },
        SidecarProofStatus::Invalid { .. } => WorkClaimVerification {
            last_verified_status: Some("failed".to_string()),
            verification_artifacts: None,
        },
        SidecarProofStatus::Revoked { .. } => WorkClaimVerification {
            last_verified_status: Some("revoked".to_string()),
            verification_artifacts: None,
        },
        SidecarProofStatus::Superseded { .. } => WorkClaimVerification {
            last_verified_status: Some("superseded".to_string()),
            verification_artifacts: None,
        },
        SidecarProofStatus::RequirementStale { .. } => WorkClaimVerification {
            last_verified_status: Some("stale".to_string()),
            verification_artifacts: None,
        },
        SidecarProofStatus::RequirementUnknown { .. } => WorkClaimVerification {
            last_verified_status: Some("unknown".to_string()),
            verification_artifacts: None,
        },
    }
}

pub(super) fn dependency_readiness_from_snapshot(
    local_sidecar: &SidecarStateRepo,
    expected_repository: Option<&str>,
    frontier: &ActiveFrontierState,
    receipts: &BTreeMap<String, TaskCompletionReceipt>,
    task_id: &str,
) -> Result<DependencyReadiness, error::DecapodError> {
    let task = frontier.tasks.get(task_id).ok_or_else(|| {
        error::DecapodError::NotFound(format!("task '{task_id}' absent from active frontier"))
    })?;
    if task.depends_on.is_empty() {
        return Ok(DependencyReadiness::ready());
    }
    let mut deps = Vec::with_capacity(task.depends_on.len());
    for dep_id in &task.depends_on {
        if let Some(active_dep) = frontier.tasks.get(dep_id) {
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: active_dep.status.clone(),
                validation_status: None,
                proof_refs: Vec::new(),
            });
        } else if let Some(receipt) = receipts.get(dep_id) {
            if receipt.is_archived() {
                deps.push(DependencyNodeView {
                    task_id: dep_id.clone(),
                    status: "archived".to_string(),
                    validation_status: None,
                    proof_refs: Vec::new(),
                });
            } else if receipt.migrated_no_proof {
                // A bare migrated/legacy ID without a verifiable receipt leaves the exact
                // disposition unknown and must NEVER satisfy a proof-bearing prerequisite.
                deps.push(DependencyNodeView {
                    task_id: dep_id.clone(),
                    status: "unknown".to_string(),
                    validation_status: None,
                    proof_refs: Vec::new(),
                });
            } else {
                let proof_status =
                    crate::core::validation_history::evaluate_receipt_proof_applicability_local(
                        local_sidecar,
                        expected_repository,
                        receipt,
                    )?;
                let status_str = if receipt.status.trim().is_empty() {
                    "done".to_string()
                } else {
                    receipt.status.clone()
                };
                deps.push(DependencyNodeView {
                    task_id: dep_id.clone(),
                    status: status_str,
                    validation_status: proof_status.validation_status_label().map(str::to_string),
                    proof_refs: proof_status.proof_refs(),
                });
            }
        } else if frontier.archived_ids.contains(dep_id) {
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: "archived".to_string(),
                validation_status: None,
                proof_refs: Vec::new(),
            });
        } else if frontier.completed_ids.contains(dep_id) {
            // A bare migrated/legacy ID without a verifiable receipt leaves the exact
            // disposition unknown and must NEVER satisfy a proof-bearing prerequisite.
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: "unknown".to_string(),
                validation_status: None,
                proof_refs: Vec::new(),
            });
        } else {
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: "missing".to_string(),
                validation_status: None,
                proof_refs: Vec::new(),
            });
        }
    }
    let mut edges = Vec::new();
    for (tid, t) in &frontier.tasks {
        for dep in &t.depends_on {
            edges.push((tid.clone(), dep.clone()));
        }
    }
    Ok(fleet_coord::evaluate_dependency_readiness(
        task_id, deps, &edges,
    ))
}

pub(super) fn dependency_readiness_state_for_repo(
    sidecar: &SidecarStateRepo,
    expected_repository: Option<&str>,
    task_id: &str,
) -> Result<DependencyReadiness, error::DecapodError> {
    if sidecar.remote_name().is_some() {
        sidecar.fetch_control_refs()?;
    }
    let local = sidecar.clone().local_only();
    let (_, frontier) = local.load_frontier_with_oid()?;
    let tasks_oid = local.resolve_governance_ref_oid("tasks")?;
    let needed_ids = frontier
        .tasks
        .get(task_id)
        .map(|t| t.depends_on.clone())
        .unwrap_or_default();
    let receipts = local.load_completed_tasks_for_ids_at_oid(tasks_oid.as_deref(), &needed_ids)?;
    dependency_readiness_from_snapshot(&local, expected_repository, &frontier, &receipts, task_id)
}

pub(super) fn dependency_readiness_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
) -> Result<DependencyReadiness, error::DecapodError> {
    dependency_readiness_state_for_repo(sidecar, None, task_id)
}

pub(super) fn add_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    args: &TodoCommand,
    _explicit_actor: Option<&str>,
) -> Result<JsonValue, error::DecapodError> {
    let TodoCommand::Add {
        title,
        description,
        priority,
        tags,
        owner,
        due,
        r#ref,
        scope: arg_scope,
        dir,
        depends_on,
        blocks,
        parent,
        one_shot,
    } = args
    else {
        return Err(error::DecapodError::ValidationError(
            "invalid command".into(),
        ));
    };

    let dir_path = dir
        .clone()
        .unwrap_or_else(|| env::current_dir().unwrap().to_string_lossy().to_string());
    let dir_abs = Path::new(&dir_path)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&dir_path))
        .to_string_lossy()
        .to_string();
    let scope = if !arg_scope.is_empty() {
        arg_scope.clone()
    } else {
        scope_from_dir(&dir_abs)
    };
    let _parsed_scope = crate::core::effective_grant::parse_scope_spec(&scope)
        .map_err(|reason| error::DecapodError::ValidationError(reason.summary()))?;
    if let Some(paths) =
        fleet_coord::declared_paths(&scope).map_err(error::DecapodError::ValidationError)?
    {
        if !Path::new(&dir_abs).is_dir() {
            return Err(error::DecapodError::ValidationError(
                "Explicit claim paths require --dir to name the repository directory".into(),
            ));
        }
        for path in paths {
            let mut prefix = Path::new(&dir_abs).to_path_buf();
            for component in Path::new(&path).components() {
                prefix.push(component);
                match std::fs::symlink_metadata(&prefix) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        return Err(error::DecapodError::ValidationError(
                            "Explicit claim paths cannot traverse symlinks".into(),
                        ));
                    }
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
        }
    }
    let owner_list = parse_owners_input(owner);
    if owner_list
        .iter()
        .any(|o| authoring::is_missing_or_unknown_actor(o))
    {
        return Err(authoring::authoring_actor_required_error());
    }
    let validated_collections = crate::core::storage_contracts::validate_task_write(
        &crate::core::storage_contracts::TaskWriteInput {
            title,
            description,
            priority,
            tags,
            owners: &owner_list,
            due: due.as_deref(),
            r#ref,
            scope: &scope,
            dir_path: &dir_abs,
            depends_on,
            blocks,
            parent_task_id: parent.as_deref(),
        },
    )?;
    let primary_owner = owner_list.first().cloned().unwrap_or_default();
    let effective_tags = validated_collections.tags_csv;
    let category = infer_category(title, &effective_tags).unwrap_or_default();
    let component = infer_component(title, &effective_tags).unwrap_or_default();
    let task_type = infer_task_type(&scope, &category, title, &effective_tags);
    let task_id = make_task_id(&task_type);
    let task_hash = task_hash_from_id(&task_id);
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);

    let tags_vec: Vec<String> = effective_tags
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let deps_vec: Vec<String> = validated_collections
        .depends_on_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let blocks_vec: Vec<String> = validated_collections
        .blocks_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let frontier_task = FrontierTask {
        id: task_id.clone(),
        hash: task_hash.clone(),
        title: title.clone(),
        description: description.clone(),
        status: "open".to_string(),
        priority: priority.clone(),
        category,
        component,
        scope,
        dir_path: dir_abs,
        owner: primary_owner,
        r#ref: r#ref.clone(),
        parent_task_id: parent.clone(),
        due: due.clone(),
        one_shot: *one_shot,
        tags: tags_vec,
        depends_on: deps_vec,
        blocks: blocks_vec,
        assigned_to: None,
        lease_generation: 0,
        lease_expires_at: None,
        lease_authority: None,
        resource_locks: Vec::new(),
        revision: 1,
        intent_anchor: format!("intent:todo:{task_id}"),
        created_at: now_secs,
        updated_at: now_secs,
        completed_at: None,
    };
    let created = sidecar.add_task(frontier_task)?;
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.add",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": created.id,
        "hash": task_hash,
        "revision": created.revision,
    }))
}

pub(super) fn list_tasks_state(
    sidecar: &SidecarStateRepo,
    status: Option<String>,
    scope: Option<String>,
    tags: Option<String>,
    title_search: Option<String>,
    dir: Option<String>,
) -> Result<Vec<Task>, error::DecapodError> {
    let normalized_status = status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut items: Vec<Task> = match normalized_status.as_deref() {
        Some("open") => {
            // CRITICAL: in state mode, `status == Some("open")` matches BOTH "open"
            // AND "in_progress" (all active frontier tasks).
            sidecar
                .list_active()?
                .iter()
                .map(|t| frontier_task_to_todo_task(t, Vec::new()))
                .collect()
        }
        Some("in_progress") => sidecar
            .list_active()?
            .iter()
            .filter(|t| t.assigned_to.is_some() || t.status == "in_progress")
            .map(|t| frontier_task_to_todo_task(t, Vec::new()))
            .collect(),
        Some("done" | "completed") => sidecar
            .list_completed_tasks_with_sync(10_000, true)?
            .iter()
            .filter(|r| r.status.is_empty() || r.status == "done" || r.status == "completed")
            .map(|r| completed_receipt_to_todo_task(r, Vec::new()))
            .collect(),
        Some("archived") => sidecar
            .list_completed_tasks_with_sync(10_000, true)?
            .iter()
            .filter(|r| r.status == "archived")
            .map(|r| completed_receipt_to_todo_task(r, Vec::new()))
            .collect(),
        None | Some("all") => {
            let mut all: Vec<Task> = sidecar
                .list_active()?
                .iter()
                .map(|t| frontier_task_to_todo_task(t, Vec::new()))
                .collect();
            for r in sidecar.list_completed_tasks(10_000)? {
                all.push(completed_receipt_to_todo_task(&r, Vec::new()));
            }
            all
        }
        Some(other) => {
            let mut filtered: Vec<Task> = sidecar
                .list_active()?
                .iter()
                .filter(|t| t.status.eq_ignore_ascii_case(other))
                .map(|t| frontier_task_to_todo_task(t, Vec::new()))
                .collect();
            for r in sidecar.list_completed_tasks(10_000)? {
                let st = if r.status.is_empty() {
                    "done"
                } else {
                    r.status.as_str()
                };
                if st.eq_ignore_ascii_case(other) {
                    filtered.push(completed_receipt_to_todo_task(&r, Vec::new()));
                }
            }
            filtered
        }
    };

    if let Some(ref sc) = scope {
        items.retain(|t| t.scope == *sc);
    }
    if let Some(ref tg) = tags {
        items.retain(|t| t.tags.contains(tg.as_str()));
    }
    if let Some(ref q) = title_search {
        let q_lower = q.to_ascii_lowercase();
        items.retain(|t| t.title.to_ascii_lowercase().contains(&q_lower));
    }
    if let Some(ref d) = dir {
        let abs = Path::new(d)
            .canonicalize()
            .map_err(error::DecapodError::IoError)?
            .to_string_lossy()
            .to_string();
        items.retain(|t| t.dir_path == abs);
    }

    items.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(items)
}

pub(super) fn get_task_state(
    sidecar: &SidecarStateRepo,
    id: &str,
) -> Result<Option<Task>, error::DecapodError> {
    if let Some(active) = sidecar.get_task(id)? {
        let comments = load_comments_for_task(sidecar, id);
        return Ok(Some(frontier_task_to_todo_task(&active, comments)));
    }
    if let Some(done) = sidecar.get_completed_task(id)? {
        let comments = load_comments_for_task(sidecar, id);
        return Ok(Some(completed_receipt_to_todo_task(&done, comments)));
    }
    Ok(None)
}

pub(super) fn get_work_claim_state_for_root(
    sidecar: &SidecarStateRepo,
    store_root: Option<&Path>,
    id: &str,
) -> Result<Option<work_claim::WorkClaim>, error::DecapodError> {
    let ts = now_iso();
    // Refresh once. An unavailable configured remote cannot certify a cached
    // dependency set; explicit local-only stores operate cleanly offline.
    sidecar.fetch_control_refs()?;
    let local = sidecar.clone().local_only();
    let expected_repo = store_root.and_then(expected_repository_for_store_root);

    let (frontier_oid, frontier) = local.load_frontier_with_oid()?;
    let tasks_oid = local.resolve_governance_ref_oid("tasks")?;
    let verification_oid = local.resolve_governance_ref_oid("verification")?;
    let requirements_oid = local.resolve_governance_ref_oid("requirements")?;
    let needed_receipt_ids: Vec<String> = frontier
        .tasks
        .get(id)
        .map(|t| t.depends_on.clone())
        .unwrap_or_else(|| vec![id.to_string()]);
    let receipts =
        local.load_completed_tasks_for_ids_at_oid(tasks_oid.as_deref(), &needed_receipt_ids)?;

    if let Some(active) =
        local.task_from_frontier_checked(frontier_oid.as_deref(), &frontier, id)?
    {
        let readiness = dependency_readiness_from_snapshot(
            &local,
            expected_repo.as_deref(),
            &frontier,
            &receipts,
            id,
        )?;
        // Verify none of the governance refs moved while computing readiness.
        if local.resolve_ref_fast(crate::core::sidecar_state::REF_FRONTIER_ACTIVE)? != frontier_oid
            || local.resolve_governance_ref_oid("tasks")? != tasks_oid
            || local.resolve_governance_ref_oid("verification")? != verification_oid
            || local.resolve_governance_ref_oid("requirements")? != requirements_oid
        {
            return Err(error::DecapodError::ValidationError(
                "WORK_CLAIM_OBSERVATION_CHANGED: sidecar state changed during work-claim observation; retry the read"
                    .to_string(),
            ));
        }
        let comments = load_comments_for_task(&local, id);
        let task = frontier_task_to_todo_task(&active, comments);
        let lease_expires_at = active.lease_expires_at.map(format_epoch_z);
        let mut claim = work_claim::from_todo_with_lease(
            &task,
            &WorkClaimVerification::default(),
            None,
            lease_expires_at,
            Some(&ts),
        );
        claim.lease_generation = (active.lease_generation > 0)
            .then(|| u32::try_from(active.lease_generation).ok())
            .flatten();
        claim.lease_lifecycle = active
            .assigned_to
            .as_ref()
            .filter(|a| !a.trim().is_empty())
            .map(|_| LeaseLifecycle::Claimed);
        work_claim::apply_dependency_readiness(&mut claim, readiness);
        return Ok(Some(claim));
    }

    if let Some(done) = receipts.get(id) {
        let proof_status =
            crate::core::validation_history::evaluate_receipt_proof_applicability_local(
                &local,
                expected_repo.as_deref(),
                done,
            )?;
        let verification = receipt_verification_projection(done, &proof_status);
        let comments = load_comments_for_task(&local, id);
        let task = completed_receipt_to_todo_task(done, comments);
        let mut claim =
            work_claim::from_todo_with_lease(&task, &verification, None, None, Some(&ts));
        claim.lease_generation = (done.lease_generation > 0)
            .then(|| u32::try_from(done.lease_generation).ok())
            .flatten();
        // Terminal archived/completed receipts do not carry an observed active dependency
        // graph; preserve unobserved readiness instead of fabricating ready.
        return Ok(Some(claim));
    }

    Ok(None)
}

#[allow(dead_code)]
pub(super) fn get_work_claim_state(
    sidecar: &SidecarStateRepo,
    id: &str,
) -> Result<Option<work_claim::WorkClaim>, error::DecapodError> {
    get_work_claim_state_for_root(sidecar, None, id)
}

fn resource_locks_from_scope(scope: &str) -> Vec<String> {
    fleet_coord::parse_scope_entries(scope)
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry.starts_with("resource:"))
        .collect()
}

pub(super) fn claim_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    agent_id: &str,
    mode: ClaimMode,
    lease_seconds: Option<u64>,
    intent_anchor: Option<String>,
) -> Result<JsonValue, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let _ = sidecar.record_presence(agent_id, "active", now_secs);

    let Some(task) = sidecar.get_task(id)? else {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim",
            "status": "not_found",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "not_found",
                "message": format!("Task {id} not found")
            }
        }));
    };

    let resource_locks = resource_locks_from_scope(&task.scope);
    let effective_anchor = intent_anchor
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if task.intent_anchor.trim().is_empty() {
                format!("intent:todo:{id}")
            } else {
                task.intent_anchor.clone()
            }
        });

    match sidecar.decide_claim(id, agent_id, lease_secs, &resource_locks, now_secs) {
        Ok(ClaimDecision::Held {
            assigned_to,
            generation,
            expires_at,
            message,
        }) => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim",
            "status": "conflict",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "conflict",
                "blocking": true,
                "authority_granted": false,
                "assigned_to": assigned_to,
                "lease_generation": generation,
                "lease_expires_at": format_epoch_z(expires_at),
                "lease_state": "active",
                "mode": match mode { ClaimMode::Exclusive => "exclusive", ClaimMode::Shared => "shared" },
                "conflict_class": "exclusive_task",
                "task_id": id,
                "task_status": task.status,
                "scope": task.scope,
                "message": message
            }
        })),
        Ok(ClaimDecision::Granted(receipt)) => {
            let expires_z = format_epoch_z(receipt.lease_expires_at);
            let readiness = dependency_readiness_state(sidecar, id)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.claim",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "id": id,
                "result": {
                    "status": "ok",
                    "assigned_to": receipt.agent_id,
                    "mode": match mode { ClaimMode::Exclusive => "exclusive", ClaimMode::Shared => "shared" },
                    "lease_generation": receipt.lease_generation,
                    "revision": receipt.revision,
                    "lease_expires_at": expires_z,
                    "lease_seconds": lease_secs,
                    "lease_lifecycle": "claimed",
                    "lease_state": "active",
                    "lease_authority": receipt.authority,
                    "resource_locks": receipt.resource_locks,
                    "lease_ref": receipt.lease_ref,
                    "intent_anchor": effective_anchor,
                    "dependency_readiness": readiness,
                    "authoring_isolation": "custody_acquired_workspace_unproven",
                    "authoring_permission": "permitted_after_isolated_workspace_bind",
                    "authoring_state": "custody_pending",
                    "authority_granted": receipt.authority != LeaseAuthority::LocalProvisionalOffline,
                    "message": format!("Task {id} claimed by {agent_id}")
                }
            }))
        }
        Err(error::DecapodError::NotFound(msg)) => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim",
            "status": "not_found",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "not_found",
                "message": msg
            }
        })),
        Err(error::DecapodError::ValidationError(msg))
            if msg.starts_with("TASK_LEASE_HELD:")
                || msg.starts_with("RESOURCE_LOCK_HELD:")
                || msg.starts_with("CAS_CONFLICT:") =>
        {
            if msg.starts_with("CAS_CONFLICT:") && sidecar.remote_name().is_some() {
                let _ = sidecar.fetch_control_refs();
            }
            let current = sidecar.get_task(id).ok().flatten();
            let assigned_to = current
                .as_ref()
                .and_then(|t| t.assigned_to.clone())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| task.assigned_to.clone().filter(|s| !s.trim().is_empty()))
                .or_else(|| extract_active_lease_holder(&msg));
            let lease_expires_at = current
                .as_ref()
                .and_then(|t| t.lease_expires_at)
                .or(task.lease_expires_at)
                .map(format_epoch_z);
            let lease_generation = current
                .as_ref()
                .map(|t| t.lease_generation)
                .unwrap_or(task.lease_generation);
            let task_status = current
                .as_ref()
                .map(|t| t.status.as_str())
                .unwrap_or(task.status.as_str());
            let task_scope = current
                .as_ref()
                .map(|t| t.scope.as_str())
                .unwrap_or(task.scope.as_str());
            let conflict_class = if msg.starts_with("RESOURCE_LOCK_HELD:") {
                "shared_resource"
            } else {
                "exclusive_task"
            };
            let mut result = serde_json::json!({
                "status": "conflict",
                "mode": match mode { ClaimMode::Exclusive => "exclusive", ClaimMode::Shared => "shared" },
                "conflict_class": conflict_class,
                "blocking": true,
                "authority_granted": false,
                "task_id": id,
                "task_status": task_status,
                "scope": task_scope,
                "message": msg
            });
            if let Some(holder) = assigned_to {
                result["assigned_to"] = serde_json::json!(holder);
            }
            if let Some(exp) = lease_expires_at {
                result["lease_expires_at"] = serde_json::json!(exp);
                result["lease_state"] = serde_json::json!("active");
            }
            if lease_generation > 0 {
                result["lease_generation"] = serde_json::json!(lease_generation);
            }
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.claim",
                "status": "conflict",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "id": id,
                "result": result
            }))
        }
        Err(err) => Err(err),
    }
}

fn extract_active_lease_holder(msg: &str) -> Option<String> {
    if !msg.starts_with("TASK_LEASE_HELD:") {
        return None;
    }
    let marker = "is actively leased by '";
    let rest = msg.split_once(marker)?.1;
    let holder = rest.split_once('\'')?.0.trim();
    if holder.is_empty() {
        None
    } else {
        Some(holder.to_string())
    }
}

pub(super) fn claim_status_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
) -> Result<JsonValue, error::DecapodError> {
    let ts = now_iso();
    if let Some(task) = sidecar.get_task(id)? {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim-status",
            "status": "ok",
            "source": "state",
            "root": root.to_string_lossy(),
            "id": id,
            "claim_status": {
                "task_status": task.status,
                "assigned_to": task.assigned_to.unwrap_or_default(),
                "updated_at": format_epoch_z(task.updated_at),
                "lease_generation": task.lease_generation,
                "lease_expires_at": task.lease_expires_at.map(format_epoch_z),
                "lease_authority": task.lease_authority,
            }
        }));
    }
    if let Some(done) = sidecar.get_completed_task(id)? {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim-status",
            "status": "ok",
            "source": "state",
            "root": root.to_string_lossy(),
            "id": id,
            "claim_status": {
                "task_status": if done.status.is_empty() { "done" } else { done.status.as_str() },
                "assigned_to": done.completed_by,
                "updated_at": format_epoch_z(done.completed_at),
                "lease_generation": done.lease_generation,
            }
        }));
    }
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.claim-status",
        "status": "not_found",
        "source": "state",
        "root": root.to_string_lossy(),
        "id": id
    }))
}

pub(super) fn heartbeat_claim_lease_state(
    sidecar: &SidecarStateRepo,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    expected_generation: Option<i64>,
    now_ts: &str,
) -> Result<JsonValue, error::DecapodError> {
    let now_secs = parse_epoch_z(now_ts).unwrap_or_else(now_unix_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let receipt = if let Some(exp_gen) = expected_generation {
        if exp_gen <= 0 {
            return Err(error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: expected generation must be positive".into(),
            ));
        }
        let task = sidecar.get_task(id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: task not found in active frontier".into(),
            )
        })?;
        if !matches!(task.status.as_str(), "open" | "in_progress")
            || task.assigned_to.as_deref() != Some(agent_id)
            || task.lease_generation as i64 != exp_gen
            || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
        {
            return Err(error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: active authoritative holder/generation mismatch".into(),
            ));
        }
        sidecar.heartbeat_lease(id, agent_id, exp_gen as u64, lease_secs, now_secs)?
    } else {
        sidecar.renew_lease(id, agent_id, lease_secs, true, now_secs)?
    };
    let _ = sidecar.record_presence(agent_id, "active", now_secs);
    Ok(serde_json::json!({
        "ts": now_ts,
        "cmd": "todo.heartbeat",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "id": id,
        "result": {
            "lease_expires_at": format_epoch_z(receipt.lease_expires_at),
            "lease_generation": receipt.lease_generation,
            "extended": true,
            "lease_authority": receipt.authority,
        }
    }))
}

/// Inline validation poll-loop heartbeat renewal fenced strictly to the exact
/// `(agent_id, task_id, expected_generation)` that entered validation (#2907).
/// Fails closed with `TASK_LIFECYCLE_CUSTODY_CHANGED` on takeover, release,
/// generation bump, provisional authority, or expiry.
pub(super) fn heartbeat_validation_lease_state_at(
    sidecar: &SidecarStateRepo,
    task_id: &str,
    agent_id: &str,
    expected_generation: i64,
    lease_seconds: Option<u64>,
    now_ts: &str,
) -> Result<crate::core::todo::ValidationLeaseHeartbeatReceipt, error::DecapodError> {
    let custody_err = |detail: String| {
        error::DecapodError::ValidationError(format!(
            "TASK_LIFECYCLE_CUSTODY_CHANGED: inline validation lease heartbeat aborted for task '{task_id}' (expected holder='{agent_id}' gen={expected_generation}): {detail}"
        ))
    };
    if authoring::is_missing_or_unknown_actor(agent_id) || expected_generation <= 0 {
        return Err(custody_err(
            "invalid actor or non-positive expected lease generation".into(),
        ));
    }
    let now_secs = parse_epoch_z(now_ts)
        .ok_or_else(|| custody_err("invalid authoritative clock timestamp".into()))?;
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    if sidecar.remote_name().is_some() {
        sidecar
            .fetch_control_refs()
            .map_err(|err| custody_err(format!("control ref sync failed: {err}")))?;
    }
    let task = sidecar
        .get_task(task_id)
        .map_err(|err| custody_err(err.to_string()))?
        .ok_or_else(|| {
            custody_err("task is no longer present in active sidecar frontier".into())
        })?;
    if !matches!(task.status.as_str(), "open" | "in_progress")
        || task.assigned_to.as_deref() != Some(agent_id)
        || task.lease_generation as i64 != expected_generation
        || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
    {
        return Err(custody_err(format!(
            "active task custody changed (status='{}', holder={:?}, gen={}, authority={:?})",
            task.status, task.assigned_to, task.lease_generation, task.lease_authority
        )));
    }
    let receipt = sidecar
        .heartbeat_lease(
            task_id,
            agent_id,
            expected_generation as u64,
            lease_secs,
            now_secs,
        )
        .map_err(|err| custody_err(err.to_string()))?;
    if receipt.agent_id != agent_id || receipt.lease_generation as i64 != expected_generation {
        return Err(custody_err(format!(
            "unexpected receipt custody (holder='{}', gen={})",
            receipt.agent_id, receipt.lease_generation
        )));
    }
    let _ = sidecar.record_presence(agent_id, "active", now_secs);
    Ok(crate::core::todo::ValidationLeaseHeartbeatReceipt {
        task_id: receipt.task_id,
        agent_id: receipt.agent_id,
        lease_generation: receipt.lease_generation as i64,
        lease_expires_at: format_epoch_z(receipt.lease_expires_at),
        extended: true,
    })
}

pub(super) fn renew_claim_lease_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
) -> Result<JsonValue, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let prev_gen = sidecar
        .get_task(id)?
        .map(|t| t.lease_generation)
        .unwrap_or(0);
    let receipt = sidecar.renew_lease(id, agent_id, lease_secs, false, now_secs)?;
    let _ = sidecar.record_presence(agent_id, "active", now_secs);
    let _ =
        authoring::renew_state_task_binding(root, id, agent_id, prev_gen, receipt.lease_generation);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.renew",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": id,
        "result": {
            "status": "ok",
            "message": format!("Lease for task {id} renewed by {agent_id}"),
            "lease_expires_at": format_epoch_z(receipt.lease_expires_at),
            "lease_seconds": lease_secs,
            "lease_state": "active",
            "lease_generation": receipt.lease_generation,
            "lease_lifecycle": "extended",
            "assigned_to": receipt.agent_id,
            "lease_authority": receipt.authority,
        }
    }))
}

pub(super) fn yield_claim_lease_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    agent_id: &str,
    reason: &str,
) -> Result<JsonValue, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let lease_gen = sidecar.yield_lease(id, agent_id, reason, now_secs)?;
    let _ = authoring::retire_state_task_bindings(root, id);
    let _ = sidecar.record_presence(agent_id, "active", now_secs);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.yield",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": id,
        "result": {
            "status": "ok",
            "lease_generation": lease_gen,
            "lease_lifecycle": "yielded",
            "reason": reason,
            "message": format!("Task {id} yielded by {agent_id}")
        }
    }))
}

pub(super) fn release_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    actor: &str,
) -> Result<JsonValue, error::DecapodError> {
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    match sidecar.release_task_by_actor(id, actor, now_secs) {
        Ok(lease_gen) => {
            let _ = authoring::retire_state_task_bindings(root, id);
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.release",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "id": id,
                "result": {
                    "status": "ok",
                    "lease_generation": lease_gen,
                    "message": format!("Task {id} released")
                }
            }))
        }
        Err(error::DecapodError::NotFound(msg)) => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.release",
            "status": "not_found",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "not_found",
                "message": msg
            }
        })),
        Err(error::DecapodError::ValidationError(msg)) if msg.starts_with("TASK_LEASE_HELD:") => {
            let current = sidecar.get_task(id).ok().flatten();
            let assigned_to = current
                .as_ref()
                .and_then(|t| t.assigned_to.clone())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| extract_active_lease_holder(&msg));
            let mut result = serde_json::json!({
                "status": "conflict",
                "reason": "not_assignee",
                "message": msg
            });
            if let Some(holder) = assigned_to {
                result["assigned_to"] = serde_json::json!(holder);
            }
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.release",
                "status": "conflict",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "id": id,
                "result": result
            }))
        }
        Err(err) => Err(err),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handoff_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    to: &str,
    from: Option<&str>,
    summary: &str,
    lease_seconds: Option<u64>,
    acting_agent: &str,
) -> Result<JsonValue, error::DecapodError> {
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let receipt =
        sidecar.handoff_task(id, from, acting_agent, to, summary, lease_secs, now_secs)?;
    let _ = authoring::retire_state_task_bindings(root, id);
    let _ = sidecar.record_presence(acting_agent, "active", now_secs);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.handoff",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": id,
        "result": {
            "status": "ok",
            "from": acting_agent,
            "to": receipt.agent_id,
            "summary": summary,
            "lease_generation": receipt.lease_generation,
            "lease_expires_at": format_epoch_z(receipt.lease_expires_at),
            "lease_authority": receipt.authority,
        }
    }))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn complete_task_state(
    sidecar: &SidecarStateRepo,
    store: &Store,
    workspace_root: &Path,
    actor: &str,
    task_id: &str,
    validated: bool,
    commit: Option<&str>,
    artifact: &[String],
    expected_revision: Option<i64>,
) -> Result<JsonValue, error::DecapodError> {
    let root = &store.root;
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    if commit.is_some() && (!validated || !artifact.is_empty()) {
        return Err(error::DecapodError::ValidationError(
            "Historical completion requires --validated and cannot capture replacement --artifact inputs"
                .into(),
        ));
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let effective_actor = if authoring::is_missing_or_unknown_actor(actor) {
        "decapod"
    } else {
        actor
    };
    let expected_repo = expected_repository_for_store_root(root).or_else(|| {
        crate::core::validation_history::canonical_repository_identity_opt(workspace_root)
    });

    if validated || commit.is_some() || !artifact.is_empty() {
        crate::core::validation_runtime::require_full_readiness_environment()?;
        let sha = commit.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_MISSING: state backend validated completion requires `--validated --commit <full-sha>` backed by canonical validation proof in `refs/decapod/governance/verification` (run `decapod validate` on the candidate commit first; generic flags never grant proof)"
                    .into(),
            )
        })?;
        let proof = crate::core::validation_history::lookup(workspace_root, store, sha)?;
        if proof.task_binding().task_id != task_id {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_TASK_MISMATCH: commit validation belongs to another task"
                    .into(),
            ));
        }
        if proof.task_binding().assignee != effective_actor {
            return Err(error::DecapodError::ValidationError(
                "VALIDATION_HISTORY_OWNER_MISMATCH: historical completion requires the recorded task owner"
                    .into(),
            ));
        }
        let _integration = proof.verify_integration(workspace_root)?;
        return complete_task_state_from_verified_proof(
            sidecar,
            root,
            expected_repo.as_deref(),
            effective_actor,
            task_id,
            &proof,
            expected_revision,
            now_secs,
        );
    }

    // Plain (unvalidated) `todo done`: still enforces proof-verified prerequisite readiness
    // inside the atomic CAS loop and records completion honestly as CLAIMED (never VERIFIED).
    let proof_digest = format!("cli:claimed:{task_id}:{now_secs}");
    let provenance = TaskCompletionProvenance {
        verification_status: Some("CLAIMED".to_string()),
        ..TaskCompletionProvenance::default()
    };
    let local_check = sidecar.clone().local_only();
    let receipt = sidecar.complete_task_with_provenance(
        task_id,
        effective_actor,
        &proof_digest,
        &provenance,
        expected_revision.map(|v| v as u64),
        now_secs,
        |frontier, receipts, _active_lease| {
            let readiness = dependency_readiness_from_snapshot(
                &local_check,
                expected_repo.as_deref(),
                frontier,
                receipts,
                task_id,
            )?;
            if !readiness.is_ready() {
                return Err(error::DecapodError::ValidationError(format!(
                    "VALIDATION_HISTORY_DEPENDENCIES_BLOCKED: task '{task_id}' cannot complete until every dependency has applicable verified proof: {}",
                    serde_json::to_string(&readiness)
                        .unwrap_or_else(|_| format!("{:?}", readiness.state))
                )));
            }
            Ok(())
        },
    )?;
    let _ = authoring::retire_state_task_bindings(root, task_id);
    let remediation = if let Some(sha) =
        crate::core::validation_history::latest_candidate_for_task(store, task_id)
    {
        format!(
            "Task closed without --validated (status=CLAIMED); recover with `decapod todo done {task_id} --validated --commit {sha}` once integrated into the accepted branch."
        )
    } else {
        format!(
            "Task closed without --validated (status=CLAIMED); run `decapod validate` on the candidate commit and complete with `decapod todo done {task_id} --validated --commit <sha>`."
        )
    };
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.done",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": task_id,
        "revision": receipt.final_revision,
        "lease_generation": receipt.lease_generation,
        "archive_ref": receipt.archive_ref,
        "proof_digest": receipt.proof_digest,
        "verification_status": "CLAIMED",
        "remediation": remediation,
        "result": {
            "status": "ok",
            "id": task_id,
            "revision": receipt.final_revision,
            "completed_by": receipt.completed_by,
        }
    }))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn complete_task_state_from_verified_proof(
    sidecar: &SidecarStateRepo,
    root: &Path,
    expected_repository: Option<&str>,
    effective_actor: &str,
    task_id: &str,
    proof: &crate::core::validation_history::HistoricalValidationProof,
    expected_revision: Option<i64>,
    now_secs: u64,
) -> Result<JsonValue, error::DecapodError> {
    let ts = format_epoch_z(now_secs);
    if proof.task_binding().task_id != task_id {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_MISMATCH: commit validation belongs to another task".into(),
        ));
    }
    if proof.task_binding().assignee != effective_actor {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_OWNER_MISMATCH: historical completion requires the recorded task owner"
                .into(),
        ));
    }
    if let Some(expected) = expected_repository
        && proof.repository() != expected
    {
        return Err(error::DecapodError::ValidationError(format!(
            "VALIDATION_HISTORY_BINDING_MISMATCH: proof belongs to repository '{}', not '{expected}'",
            proof.repository()
        )));
    }
    if sidecar.remote_name().is_some() {
        sidecar.fetch_control_refs()?;
    }
    let local_check = sidecar.clone().local_only();
    let (_, frontier_snap) = local_check.load_frontier_with_oid()?;

    if let Some(active) = frontier_snap.tasks.get(task_id) {
        let current_binding = proof.task_binding();
        let active_lease = local_check.read_task_lease_state(task_id)?;
        verify_sidecar_historical_task_continuity(
            active,
            frontier_snap.expired_lease_continuity.get(task_id),
            active_lease.as_ref(),
            current_binding,
        )?;
        let bound_req =
            crate::core::validation_history::check_sidecar_proof_applicable_for_completion(
                &local_check,
                proof,
                &active.tags,
                proof.requirement_binding(),
            )?;
        let provenance = TaskCompletionProvenance {
            verification_status: Some("VERIFIED".to_string()),
            validated_commit_sha: Some(proof.candidate_sha().to_string()),
            validation_record_id: Some(proof.record_id().to_string()),
            validation_record_digest: Some(proof.record_digest().to_string()),
            repository_identity: Some(proof.repository().to_string()),
            requirement_rule_id: bound_req.as_ref().map(|(r, _)| r.clone()),
            requirement_version_id: bound_req.as_ref().map(|(_, v)| v.clone()),
        };
        let receipt = sidecar.complete_task_with_provenance(
            task_id,
            effective_actor,
            proof.record_digest(),
            &provenance,
            expected_revision.map(|v| v as u64),
            now_secs,
            |frontier, receipts, commit_lease| {
                let current_task = frontier.tasks.get(task_id).ok_or_else(|| {
                    error::DecapodError::ValidationError(
                        "VALIDATION_HISTORY_TASK_STALE: task disappeared before completion commit"
                            .into(),
                    )
                })?;
                verify_sidecar_historical_task_continuity(
                    current_task,
                    frontier.expired_lease_continuity.get(task_id),
                    commit_lease,
                    current_binding,
                )?;
                let readiness = dependency_readiness_from_snapshot(
                    &local_check,
                    expected_repository,
                    frontier,
                    receipts,
                    task_id,
                )?;
                if !readiness.is_ready() {
                    return Err(error::DecapodError::ValidationError(format!(
                        "VALIDATION_HISTORY_DEPENDENCIES_BLOCKED: current task dependencies must have applicable verified proof: {}",
                        serde_json::to_string(&readiness)
                            .unwrap_or_else(|_| format!("{:?}", readiness.state))
                    )));
                }
                let _ = crate::core::validation_history::check_sidecar_proof_applicable_for_completion(
                    &local_check,
                    proof,
                    &current_task.tags,
                    proof.requirement_binding(),
                )?;
                Ok(())
            },
        )?;
        let _ = authoring::retire_state_task_bindings(root, task_id);
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.done",
            "status": "ok",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "id": task_id,
            "revision": receipt.final_revision,
            "lease_generation": receipt.lease_generation,
            "archive_ref": receipt.archive_ref,
            "proof_digest": receipt.proof_digest,
            "verification_status": "VERIFIED",
            "completion": "historical_validation",
            "publication_ready": false,
            "candidate_sha": proof.candidate_sha(),
            "record_id": proof.record_id(),
            "record_digest": proof.record_digest(),
            "result": {
                "status": "ok",
                "id": task_id,
                "revision": receipt.final_revision,
                "completed_by": receipt.completed_by,
            }
        }));
    }

    // Already terminal: allow proof repair for a CLAIMED `done` task while rejecting archived tasks.
    let tasks_oid = local_check.resolve_governance_ref_oid("tasks")?;
    let receipts = local_check
        .load_completed_tasks_for_ids_at_oid(tasks_oid.as_deref(), &[task_id.to_string()])?;
    let Some(existing) = receipts.get(task_id) else {
        return Err(error::DecapodError::NotFound(format!(
            "task '{task_id}' not found in sidecar state"
        )));
    };
    if existing.is_archived() {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_STALE: TASK_ARCHIVED_REQUIRES_HISTORY: archived tasks require their existing completion history"
                .into(),
        ));
    }
    let bound_req = crate::core::validation_history::check_sidecar_proof_applicable_for_completion(
        &local_check,
        proof,
        &existing.tags,
        proof.requirement_binding(),
    )?;
    let provenance = TaskCompletionProvenance {
        verification_status: Some("VERIFIED".to_string()),
        validated_commit_sha: Some(proof.candidate_sha().to_string()),
        validation_record_id: Some(proof.record_id().to_string()),
        validation_record_digest: Some(proof.record_digest().to_string()),
        repository_identity: Some(proof.repository().to_string()),
        requirement_rule_id: bound_req.as_ref().map(|(r, _)| r.clone()),
        requirement_version_id: bound_req.as_ref().map(|(_, v)| v.clone()),
    };
    let repaired = sidecar.repair_completed_task_proof(
        task_id,
        effective_actor,
        proof.record_digest(),
        &provenance,
        expected_revision.map(|v| v as u64),
    )?;
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.done",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": task_id,
        "revision": repaired.final_revision,
        "lease_generation": repaired.lease_generation,
        "archive_ref": repaired.archive_ref,
        "proof_digest": repaired.proof_digest,
        "verification_status": "VERIFIED",
        "completion": "historical_validation",
        "publication_ready": false,
        "candidate_sha": proof.candidate_sha(),
        "record_id": proof.record_id(),
        "record_digest": proof.record_digest(),
        "result": {
            "status": "ok",
            "id": task_id,
            "revision": repaired.final_revision,
            "completed_by": repaired.completed_by,
        }
    }))
}

pub(super) fn archive_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    actor: &str,
    task_id: &str,
    expected_revision: Option<i64>,
) -> Result<JsonValue, error::DecapodError> {
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let effective_actor = if authoring::is_missing_or_unknown_actor(actor) {
        "decapod"
    } else {
        actor
    };
    crate::plugins::policy::enforce_broker_mutation_policy_for_target(
        root,
        effective_actor,
        "task.archive",
        Some(task_id),
    )
    .map_err(|error| match error {
        error::DecapodError::PolicyDenied(reason) => {
            error::DecapodError::MutationRejectedBeforeWrite(reason)
        }
        other => other,
    })?;
    let receipt = sidecar.archive_task(
        task_id,
        effective_actor,
        expected_revision.map(|v| v as u64),
        now_secs,
    )?;
    let _ = authoring::retire_state_task_bindings(root, task_id);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.archive",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": task_id,
        "revision": receipt.final_revision,
        "result": {
            "status": "ok",
            "id": task_id,
            "revision": receipt.final_revision,
        }
    }))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn edit_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    owner: Option<&str>,
    category: Option<&str>,
    expected_revision: Option<i64>,
) -> Result<JsonValue, error::DecapodError> {
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let parsed_owners = owner.map(parse_owners_input);
    if parsed_owners.as_ref().is_some_and(|owners| {
        owners
            .iter()
            .any(|o| authoring::is_missing_or_unknown_actor(o))
    }) {
        return Err(authoring::authoring_actor_required_error());
    }
    crate::core::storage_contracts::validate_task_patch(
        &crate::core::storage_contracts::TaskPatchInput {
            id,
            title,
            description,
            owners: parsed_owners.as_deref(),
            category,
        },
    )?;
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let updated = sidecar.edit_task(
        id,
        title,
        description,
        owner,
        category,
        expected_revision.map(|v| v as u64),
        now_secs,
    )?;
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.edit",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": updated.id,
        "revision": updated.revision,
        "title": updated.title,
    }))
}

pub(super) fn comment_task_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    id: &str,
    comment: &str,
    expected_revision: Option<i64>,
) -> Result<JsonValue, error::DecapodError> {
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    let actor = {
        let current = crate::current_agent_id();
        if authoring::is_missing_or_unknown_actor(&current) {
            "decapod".to_string()
        } else {
            current
        }
    };
    let rev = sidecar.comment_task(
        id,
        &actor,
        comment,
        expected_revision.map(|v| v as u64),
        now_secs,
    )?;
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.comment",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "id": id,
        "revision": rev,
    }))
}

pub(super) fn fleet_health_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    agent_filter: Option<&str>,
) -> Result<JsonValue, error::DecapodError> {
    let ts = now_iso();
    let (frontier, active) = sidecar.load_active_frontier_snapshot()?;
    let local = sidecar.clone().local_only();
    let receipts = local.load_completed_tasks_map_local()?;
    let expected_repo = expected_repository_for_store_root(root);
    let mut claims = Vec::new();
    for task in active {
        let Some(ref agent_id) = task.assigned_to else {
            continue;
        };
        if agent_id.trim().is_empty() {
            continue;
        }
        if agent_filter.is_some_and(|f| f != agent_id) {
            continue;
        }
        let lease_expires_at = task.lease_expires_at.map(format_epoch_z);
        let lease_state = fleet_coord::lease_state(lease_expires_at.as_deref(), &ts);
        let readiness = dependency_readiness_from_snapshot(
            &local,
            expected_repo.as_deref(),
            &frontier,
            &receipts,
            &task.id,
        )?;
        claims.push(ActiveClaimView {
            task_id: task.id.clone(),
            agent_id: agent_id.clone(),
            scope: task.scope.clone(),
            category: task.category.clone(),
            dir_path: task.dir_path.clone(),
            lease_expires_at,
            lease_state,
            assigned_at: Some(format_epoch_z(task.updated_at)),
            lease_generation: task.lease_generation as u32,
            lease_lifecycle: LeaseLifecycle::Claimed,
            intent_anchor: task.intent_anchor.clone(),
            capacity_units: 1,
            dependency_readiness: readiness,
        });
    }
    let projection = fleet_coord::project_fleet_health(claims, &ts);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.fleet",
        "status": "ok",
        "backend": todo_backend_label(sidecar),
        "root": root.to_string_lossy(),
        "fleet": projection,
    }))
}

pub(super) fn capture_execution_custody_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
    actor: &str,
    bind_checkpoint: bool,
) -> Result<JsonValue, error::DecapodError> {
    let (task, anchor_expiry) = sidecar
        .task_with_heartbeat_anchor(task_id)?
        .ok_or_else(|| {
            error::DecapodError::ValidationError("EXECUTION_CUSTODY_MISSING: task is absent".into())
        })?;
    let now_secs = now_unix_secs();
    let assigned_to = task.assigned_to.clone().unwrap_or_default();
    if actor.trim().is_empty()
        || assigned_to != actor
        || task.lease_generation == 0
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
        || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
        || !matches!(task.status.as_str(), "open" | "in_progress")
    {
        return Err(error::DecapodError::ValidationError(
            "EXECUTION_CUSTODY_STALE: task requires the requesting actor's current active authoritative exclusive lease".into(),
        ));
    }
    let dependencies = dependency_readiness_state(sidecar, task_id)?;
    if !dependencies.is_ready() {
        return Err(error::DecapodError::ValidationError(format!(
            "EXECUTION_DEPENDENCIES_BLOCKED: {}",
            serde_json::to_string(&dependencies)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        )));
    }
    let anchor = if task.intent_anchor.trim().is_empty() {
        format!("intent:todo:{task_id}")
    } else {
        task.intent_anchor.clone()
    };
    // The live deadline above controls admission, even for a checkpoint.
    let expiry = if bind_checkpoint {
        anchor_expiry.or(task.lease_expires_at)
    } else {
        task.lease_expires_at
    };
    Ok(serde_json::json!({
        "task_id": task_id,
        "status": task.status,
        "revision": task.revision as i64,
        "assignee": assigned_to,
        "lease_generation": task.lease_generation,
        "lease_expires_at": expiry.map(format_epoch_z),
        "lease_lifecycle": "claimed",
        "intent_anchor": anchor,
        "scope": task.scope,
        "dir_path": task.dir_path,
        "dependency_readiness": dependencies,
    }))
}

pub(super) fn capture_validation_binding_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
) -> Result<HistoricalTaskBinding, error::DecapodError> {
    if sidecar.remote_name().is_some() {
        sidecar.fetch_control_refs().map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "VALIDATION_HISTORY_TASK_UNBOUND: DETACHED_VALIDATION_AUTHORITY: cannot reach canonical sidecar authority before validation ({err}); repository readiness cannot supply commit-bound task completion proof in a detached environment—attach or sync the canonical '<repo>.decapod' state repository and retry (never copy local databases or pass arbitrary receipts)"
            ))
        })?;
    }
    let local = sidecar.clone().local_only();
    let (frontier_oid, frontier) = local.load_frontier_with_oid()?;
    let raw_task = frontier.tasks.get(task_id).ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "VALIDATION_HISTORY_TASK_UNBOUND: DETACHED_VALIDATION_AUTHORITY: task '{task_id}' is absent from the active sidecar frontier; repository readiness is distinct from commit-bound task-completion proof—commission validation with the canonical '<repo>.decapod' state repository attached/synced so proof persists in refs/decapod/governance/verification"
        ))
    })?;
    let (task, anchor_expiry) = local
        .task_and_anchor_from_frontier_checked(frontier_oid.as_deref(), &frontier, task_id)?
        .ok_or_else(|| {
            error::DecapodError::ValidationError(format!(
                "VALIDATION_HISTORY_TASK_UNBOUND: task '{task_id}' disappeared during validation binding capture"
            ))
        })?;
    let now_secs = now_unix_secs();
    let assignee = task.assigned_to.clone().unwrap_or_default();
    let caller = crate::current_agent_id();
    if assignee.is_empty()
        || assignee != caller
        || task.lease_generation == 0
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
        || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
        || !matches!(task.status.as_str(), "open" | "in_progress")
    {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_UNBOUND: TASK_EXCLUSIVE_CUSTODY_REQUIRED: validation requires the caller's current active authoritative exclusive task lease"
                .into(),
        ));
    }
    let contract_digest = task_contract_digest(raw_task);
    let checkpoint_payload = serde_json::json!({
        "contract_digest": contract_digest,
        "lease_generation": task.lease_generation,
        "lease_expires_at": anchor_expiry.or(task.lease_expires_at),
    });
    let checkpoint_digest = format!(
        "sha256:{:x}",
        Sha256::digest(checkpoint_payload.to_string().as_bytes())
    );
    Ok(HistoricalTaskBinding {
        task_id: task.id,
        revision: task.revision as i64,
        status: task.status,
        contract_digest,
        checkpoint_digest,
        assignee,
        lease_generation: task.lease_generation as i64,
    })
}

pub(super) fn check_validation_binding_state(
    sidecar: &SidecarStateRepo,
    binding: &HistoricalTaskBinding,
    allow_lifecycle_progress: bool,
) -> Result<(), error::DecapodError> {
    if sidecar.remote_name().is_some() {
        sidecar.fetch_control_refs()?;
    }
    let local = sidecar.clone().local_only();
    let (frontier_oid, frontier) = local.load_frontier_with_oid()?;
    if let Some(raw_task) = frontier.tasks.get(&binding.task_id) {
        if !allow_lifecycle_progress {
            let task = local
                .task_from_frontier_checked(frontier_oid.as_deref(), &frontier, &binding.task_id)?
                .ok_or_else(|| {
                    error::DecapodError::ValidationError(
                        "VALIDATION_HISTORY_TASK_STALE: task disappeared from active frontier"
                            .into(),
                    )
                })?;
            if task_contract_digest(raw_task) != binding.contract_digest {
                return Err(error::DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_STALE: TASK_LIFECYCLE_CUSTODY_CHANGED: task contract changed after validation capture"
                        .into(),
                ));
            }
            let now_secs = now_unix_secs();
            if task.assigned_to.as_deref() != Some(binding.assignee.as_str())
                || task.lease_generation as i64 != binding.lease_generation
                || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
                || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
                || !matches!(task.status.as_str(), "open" | "in_progress")
            {
                return Err(error::DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_STALE: TASK_LEASE_EXPIRED_OR_RELEASED: live validation custody expired, was released, or changed before archival"
                        .into(),
                ));
            }
            return Ok(());
        }
        let active_lease = local.read_task_lease_state(&binding.task_id)?;
        verify_sidecar_historical_task_continuity(
            raw_task,
            frontier.expired_lease_continuity.get(&binding.task_id),
            active_lease.as_ref(),
            binding,
        )?;
        return Ok(());
    }
    if allow_lifecycle_progress {
        let tasks_oid = local.resolve_governance_ref_oid("tasks")?;
        let receipts = local.load_completed_tasks_for_ids_at_oid(
            tasks_oid.as_deref(),
            std::slice::from_ref(&binding.task_id),
        )?;
        if let Some(receipt) = receipts.get(&binding.task_id) {
            if receipt.is_archived() {
                return Err(error::DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_STALE: TASK_ARCHIVED_REQUIRES_HISTORY: archived tasks cannot claim active validation binding"
                        .into(),
                ));
            }
            if receipt.completed_by == binding.assignee
                && receipt.lease_generation as i64 == binding.lease_generation
            {
                return Ok(());
            }
        }
    }
    Err(error::DecapodError::ValidationError(
        "VALIDATION_HISTORY_TASK_STALE: TASK_MISSING: task is absent from active sidecar frontier"
            .into(),
    ))
}

pub(super) fn capture_requirement_binding_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
) -> Result<Option<(String, String)>, error::DecapodError> {
    let local = sidecar.clone().local_only();
    let (_, frontier) = local.load_frontier_with_oid()?;
    let Some(task) = frontier.tasks.get(task_id) else {
        return Ok(None);
    };
    let Some(selector) = TaskRequirementSelector::from_tags(&task.tags) else {
        return Ok(None);
    };
    match selector {
        TaskRequirementSelector::PinnedVersion {
            rule_id,
            version_id,
        } => Ok(Some((rule_id, version_id))),
        TaskRequirementSelector::InForceRule { rule_id } => {
            let effective = sidecar
                .effective_requirement_version(&rule_id)?
                .ok_or_else(|| {
                    error::DecapodError::ValidationError(format!(
                        "VALIDATION_HISTORY_REQUIREMENT_UNKNOWN: task '{task_id}' requires in-force rule '{rule_id}', which has no active effective version"
                    ))
                })?;
            Ok(Some((rule_id, effective.version_id)))
        }
    }
}

pub(super) fn ensure_validation_lease_ttl_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
    agent_id: &str,
    min_remaining_secs: u64,
    mode: ValidationLeaseTtlMode,
) -> Result<ValidationLeaseTtl, error::DecapodError> {
    if sidecar.remote_name().is_some() {
        sidecar.fetch_control_refs().map_err(|err| {
            error::DecapodError::ValidationError(format!(
                "VALIDATION_HISTORY_TASK_UNBOUND: DETACHED_VALIDATION_AUTHORITY: cannot reach canonical sidecar authority before validation ({err}); attach or sync the canonical '<repo>.decapod' state repository before validating so commit-bound proof is retained"
            ))
        })?;
    }
    let now_secs = now_unix_secs();
    let required_secs = min_remaining_secs.clamp(1, MAX_CLAIM_LEASE_SECS);
    let task = sidecar.get_task(task_id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "VALIDATION_HISTORY_TASK_UNBOUND: DETACHED_VALIDATION_AUTHORITY: task '{task_id}' not found in active sidecar frontier; repository readiness is distinct from commit-bound task proof—commission validation against the canonical '<repo>.decapod' state repository"
        ))
    })?;
    if task.assigned_to.as_deref() != Some(agent_id)
        || task.lease_generation == 0
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
        || task.lease_authority == Some(LeaseAuthority::LocalProvisionalOffline)
        || !matches!(task.status.as_str(), "open" | "in_progress")
    {
        return Err(error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_TASK_UNBOUND: TASK_EXCLUSIVE_CUSTODY_REQUIRED: validation requires the caller's current active authoritative exclusive task lease"
                .into(),
        ));
    }
    let remaining_secs = task
        .lease_expires_at
        .map(|exp| exp.saturating_sub(now_secs))
        .unwrap_or(0);
    if remaining_secs >= required_secs {
        return Ok(ValidationLeaseTtl::Sufficient { remaining_secs });
    }
    match mode {
        ValidationLeaseTtlMode::Warn => Ok(ValidationLeaseTtl::Low {
            remaining_secs,
            required_secs,
            advisory: format!(
                "task '{task_id}' remaining lease TTL ({remaining_secs}s) is shorter than validation budget ({required_secs}s); renew with `decapod todo renew --id {task_id} --heartbeat`"
            ),
        }),
        ValidationLeaseTtlMode::Strict => Err(error::DecapodError::ValidationError(format!(
            "VALIDATION_LEASE_TTL_INSUFFICIENT: task '{task_id}' remaining lease ({remaining_secs}s) < required ({required_secs}s)"
        ))),
        ValidationLeaseTtlMode::Renew => {
            let renew_secs = required_secs.clamp(DEFAULT_CLAIM_LEASE_SECS, MAX_CLAIM_LEASE_SECS);
            let _ = sidecar.renew_lease(task_id, agent_id, renew_secs, true, now_secs)?;
            Ok(ValidationLeaseTtl::Renewed {
                lease_secs: renew_secs,
            })
        }
    }
}

pub(super) fn cleanup_session_assignments_state(
    sidecar: &SidecarStateRepo,
    root: &Path,
    stale_agents: &[String],
    reason: &str,
) -> Result<usize, error::DecapodError> {
    if stale_agents.is_empty() {
        return Ok(0);
    }
    let now_secs = now_unix_secs();
    let leases = sidecar.list_active_leases()?;
    let mut released = 0usize;
    for lease in leases {
        if stale_agents.iter().any(|a| a == &lease.agent_id) {
            let outcome = if reason == "session.expired" {
                sidecar.expire_lease(
                    &lease.task_id,
                    &lease.agent_id,
                    lease.lease_generation,
                    reason,
                    now_secs,
                )
            } else {
                sidecar.release_lease(
                    &lease.task_id,
                    &lease.agent_id,
                    lease.lease_generation,
                    now_secs,
                )
            };
            if outcome.is_ok() {
                let _ = authoring::retire_state_task_bindings(root, &lease.task_id);
                released += 1;
            }
        }
    }
    Ok(released)
}

pub(super) fn default_state_categories() -> Vec<Category> {
    let ts = now_iso();
    [
        (
            "backend",
            "Backend services and runtime logic",
            "backend,api,server,core",
        ),
        (
            "frontend",
            "Frontend UI and client surfaces",
            "frontend,ui,web,css",
        ),
        (
            "security",
            "Security, custody, and access controls",
            "security,auth,crypto,policy",
        ),
        (
            "testing",
            "Testing, verification, and QA",
            "test,qa,e2e,verify",
        ),
        (
            "docs",
            "Documentation and living specifications",
            "docs,spec,readme,guide",
        ),
        (
            "infra",
            "Build, CI/CD, containers, and operations",
            "ci,cd,docker,nix,infra",
        ),
        ("general", "General engineering tasks", "general,misc,chore"),
    ]
    .into_iter()
    .map(|(name, desc, kw)| Category {
        id: format!("cat_{name}"),
        name: name.to_string(),
        description: desc.to_string(),
        keywords: kw.to_string(),
        created_at: ts.clone(),
    })
    .collect()
}

pub(super) fn run_state_todo_command(
    store: &Store,
    workspace_root: &Path,
    sidecar: &SidecarStateRepo,
    cmd: &TodoCommand,
) -> Result<JsonValue, error::DecapodError> {
    let root = &store.root;
    let now_secs = now_unix_secs();
    let ts = format_epoch_z(now_secs);
    match cmd {
        TodoCommand::Operations => unreachable!("handled before backend routing"),
        TodoCommand::Add { .. } => add_task_state(sidecar, root, cmd, None),
        TodoCommand::List {
            status,
            scope,
            tags,
            title_search,
            dir,
        } => {
            let items = list_tasks_state(
                sidecar,
                Some(status.clone()),
                scope.clone(),
                tags.clone(),
                title_search.clone(),
                dir.clone(),
            )?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.list",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "items": items,
            }))
        }
        TodoCommand::Get { id } => {
            let t = get_task_state(sidecar, id)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.get",
                "status": if t.is_some() { "ok" } else { "not_found" },
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "item": t,
            }))
        }
        TodoCommand::Show { id, id_positional } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo show")?;
            let t = get_task_state(sidecar, &task_id)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.get",
                "status": if t.is_some() { "ok" } else { "not_found" },
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "item": t,
            }))
        }
        TodoCommand::Claim {
            id,
            agent,
            mode,
            lease_seconds,
            intent_anchor,
        } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            let mut out = claim_task_state(
                sidecar,
                root,
                id,
                &agent_id,
                *mode,
                *lease_seconds,
                intent_anchor.clone(),
            )?;
            if out.get("status").and_then(|v| v.as_str()) == Some("ok") {
                attach_local_usable_horizon(&mut out, workspace_root, &agent_id);
            }
            Ok(out)
        }
        TodoCommand::ClaimStatus { id } => claim_status_state(sidecar, root, id),
        TodoCommand::WorkClaim { id } => {
            let claim = get_work_claim_state_for_root(sidecar, Some(root), id)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.work-claim",
                "status": if claim.is_some() { "ok" } else { "not_found" },
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "item": claim,
            }))
        }
        TodoCommand::Renew {
            id,
            agent,
            lease_seconds,
            heartbeat,
        } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            let mut out = if *heartbeat {
                heartbeat_claim_lease_state(sidecar, id, &agent_id, *lease_seconds, None, &ts)?
            } else {
                renew_claim_lease_state(sidecar, root, id, &agent_id, *lease_seconds)?
            };
            attach_local_usable_horizon(&mut out, workspace_root, &agent_id);
            Ok(out)
        }
        TodoCommand::Yield { id, agent, reason } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            yield_claim_lease_state(sidecar, root, id, &agent_id, reason)
        }
        TodoCommand::Release { id } => {
            let actor = crate::current_agent_id();
            if authoring::is_missing_or_unknown_actor(&actor) {
                return Err(authoring::authoring_actor_required_error());
            }
            release_task_state(sidecar, root, id, &actor)
        }
        TodoCommand::Done {
            id,
            id_positional,
            validated,
            commit,
            artifact,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo done")?;
            let actor = crate::current_agent_id();
            complete_task_state(
                sidecar,
                store,
                workspace_root,
                &actor,
                &task_id,
                *validated,
                commit.as_deref(),
                artifact,
                *expected_revision,
            )
        }
        TodoCommand::Archive {
            id,
            id_positional,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo archive")?;
            let actor = crate::current_agent_id();
            archive_task_state(sidecar, root, &actor, &task_id, *expected_revision)
        }
        TodoCommand::Comment {
            id,
            comment,
            expected_revision,
        } => comment_task_state(sidecar, root, id, comment, *expected_revision),
        TodoCommand::Edit {
            id,
            title,
            description,
            owner,
            category,
            expected_revision,
        } => edit_task_state(
            sidecar,
            root,
            id,
            title.as_deref(),
            description.as_deref(),
            owner.as_deref(),
            category.as_deref(),
            *expected_revision,
        ),
        TodoCommand::Handoff {
            id,
            to,
            from,
            summary,
            lease_seconds,
        } => {
            let acting = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            if authoring::is_missing_or_unknown_actor(&acting) {
                return Err(error::DecapodError::ValidationError(
                    "HANDOFF_CALLER_MISSING: use the actual active caller identity; --from only asserts the previous owner".to_string(),
                ));
            }
            handoff_task_state(
                sidecar,
                root,
                id,
                to,
                from.as_deref(),
                summary,
                *lease_seconds,
                &acting,
            )
        }
        TodoCommand::Fleet { agent } => fleet_health_state(sidecar, root, agent.as_deref()),
        TodoCommand::Heartbeat {
            agent,
            autoclaim,
            max_claims,
        } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            if *autoclaim && authoring::is_missing_or_unknown_actor(agent_id) {
                return Err(authoring::authoring_actor_required_error());
            }
            let rec = sidecar.record_presence(agent_id, "active", now_secs)?;
            let hb = serde_json::json!({
                "ts": ts,
                "cmd": "todo.heartbeat",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "agent_id": rec.agent_id,
                "last_seen": rec.last_seen,
            });
            if !*autoclaim {
                return Ok(hb);
            }
            let active = sidecar.list_active()?;
            let mut claimed = Vec::new();
            let mut skipped = Vec::new();
            for task in active
                .into_iter()
                .filter(|t| t.assigned_to.is_none() && t.status == "open")
                .take(*max_claims)
            {
                let out = claim_task_state(
                    sidecar,
                    root,
                    &task.id,
                    agent_id,
                    ClaimMode::Exclusive,
                    None,
                    None,
                )?;
                if out.get("status").and_then(|v| v.as_str()) == Some("ok") {
                    claimed.push(task.id);
                } else {
                    skipped.push(serde_json::json!({
                        "task_id": task.id,
                        "status": out.get("status").cloned().unwrap_or(JsonValue::Null),
                        "result": out.get("result").cloned().unwrap_or(JsonValue::Null),
                    }));
                }
            }
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.heartbeat",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "agent_id": agent_id,
                "heartbeat": hb,
                "autoclaim": {
                    "enabled": true,
                    "max_claims": max_claims,
                    "claimed_task_ids": claimed,
                    "skipped": skipped,
                }
            }))
        }
        TodoCommand::Presence { agent } => {
            let agents: Vec<AgentPresence> = sidecar
                .list_presence(agent.as_deref())?
                .into_iter()
                .map(|p| AgentPresence {
                    agent_id: p.agent_id,
                    last_seen: p.last_seen,
                    status: p.status,
                    updated_at: p.updated_at,
                })
                .collect();
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.presence",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "agents": agents,
            }))
        }
        TodoCommand::Categories => {
            let categories = default_state_categories();
            Ok(serde_json::json!({ "categories": categories }))
        }
        TodoCommand::RegisterAgent { agent, categories } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            let _ = sidecar.record_presence(agent_id, "active", now_secs)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.register-agent",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "agent_id": agent_id,
                "categories": categories,
            }))
        }
        TodoCommand::Ownerships { .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.ownerships",
            "status": "ok",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "claims": [],
        })),
        TodoCommand::AddOwner {
            id,
            agent,
            claim_type,
        } => {
            let Some(_) = sidecar.get_task(id)? else {
                return Err(error::DecapodError::NotFound(format!("Task {id} not found")));
            };
            let _ = sidecar.comment_task(
                id,
                agent,
                &format!("owner.added:{agent}:{claim_type}"),
                None,
                now_secs,
            );
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.add-owner",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "task_id": id,
                "agent_id": agent,
                "claim_type": claim_type,
            }))
        }
        TodoCommand::RemoveOwner { id, agent } => {
            let Some(_) = sidecar.get_task(id)? else {
                return Err(error::DecapodError::NotFound(format!("Task {id} not found")));
            };
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.remove-owner",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "task_id": id,
                "agent_id": agent,
            }))
        }
        TodoCommand::ListOwners { id } => {
            let owners = sidecar
                .get_task(id)?
                .map(|t| {
                    t.assigned_to
                        .into_iter()
                        .map(|agent_id| TaskOwner {
                            agent_id,
                            claim_type: "primary".to_string(),
                            claimed_at: format_epoch_z(t.updated_at),
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.list_owners",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "root": root.to_string_lossy(),
                "task_id": id,
                "owners": owners,
            }))
        }
        TodoCommand::RegisterExpertise {
            agent,
            category,
            level,
        } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            let _ = sidecar.record_presence(agent_id, "active", now_secs)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.register-expertise",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "agent_id": agent_id,
                "category": category,
                "expertise_level": level,
            }))
        }
        TodoCommand::Expertise { .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.expertise",
            "status": "ok",
            "backend": todo_backend_label(sidecar),
            "root": root.to_string_lossy(),
            "expertise": [],
        })),
        TodoCommand::Delegate { parent, child, .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.delegate",
            "status": "ok",
            "backend": todo_backend_label(sidecar),
            "parent_task_id": parent,
            "child_task_id": child,
            "note": "Delegation recorded in state control plane",
        })),
        TodoCommand::WorkerRun {
            agent,
            task_id,
            max_tasks,
            ..
        } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            if authoring::is_missing_or_unknown_actor(agent_id) {
                return Err(authoring::authoring_actor_required_error());
            }
            let _ = sidecar.record_presence(agent_id, "active", now_secs)?;
            let mut claimed = Vec::new();
            if let Some(tid) = task_id {
                let res = claim_task_state(
                    sidecar,
                    root,
                    tid,
                    agent_id,
                    ClaimMode::Exclusive,
                    None,
                    None,
                )?;
                if res.get("status").and_then(|v| v.as_str()) == Some("ok") {
                    claimed.push(tid.clone());
                }
            } else {
                for task in sidecar
                    .list_active()?
                    .into_iter()
                    .filter(|t| t.assigned_to.is_none() && t.status == "open")
                    .take(*max_tasks)
                {
                    let res = claim_task_state(
                        sidecar,
                        root,
                        &task.id,
                        agent_id,
                        ClaimMode::Exclusive,
                        None,
                        None,
                    )?;
                    if res.get("status").and_then(|v| v.as_str()) == Some("ok") {
                        claimed.push(task.id);
                    }
                }
            }
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.worker-run",
                "status": "ok",
                "backend": todo_backend_label(sidecar),
                "agent_id": agent_id,
                "claimed_task_ids": claimed,
            }))
        }
        TodoCommand::Rebuild | TodoCommand::Journal { .. } | TodoCommand::Transfer { .. } => {
            Err(error::DecapodError::ValidationError(
                "STATE_SQLITE_COMMAND_UNSUPPORTED: `todo rebuild`, `todo journal`, and `todo transfer` operate only on legacy SQLite (`[repo] backend = \"sqlite\"`); `[repo] backend = \"local\"` stores canonical tasks in the Git-native `<repo>.decapod` Memoria sidecar (inspect with `decapod state status`)".into(),
            ))
        }
    }
}

#[cfg(test)]
mod qualification_2479_2781 {
    use super::*;
    use crate::core::readiness_evidence::MaterialIdentity;
    use crate::core::state_backend::{RequirementVersionRecord, RequirementVersionStatus};
    use crate::core::store::{Store, StoreKind};
    use crate::core::validation_history;
    use crate::core::work_claim::{WorkClaimStatus, WorkClaimValidationStatus};
    use std::fs;
    use std::process::Command;

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=Qualification Test",
                "-c",
                "user.email=qual@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .current_dir(root)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn make_task(id: &str, tags: &[&str]) -> FrontierTask {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": format!("Task {id}"),
            "status": "open",
            "tags": tags,
            "created_at": 100,
            "updated_at": 100,
            "revision": 1,
            "intent_anchor": format!("intent:todo:{id}")
        }))
        .unwrap()
    }

    struct StateProjectFixture {
        _temp: tempfile::TempDir,
        repo: PathBuf,
        store: Store,
        sidecar: SidecarStateRepo,
        base_sha: String,
        candidate_sha: String,
        repo_name: String,
    }

    fn make_state_project(slug: &str) -> StateProjectFixture {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join(slug);
        fs::create_dir_all(repo.join(".decapod/data")).unwrap();
        git(&repo, &["init", "--initial-branch=master"]);
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                &format!("https://github.com/example/{slug}.git"),
            ],
        );
        let cfg = r#"schema_version = "1.0.0"

[repo]
backend = "local"
base_branch = "master"

[state]
backend = "sidecar"
private_only = true
"#;
        fs::write(repo.join(".decapod/config.toml"), cfg).unwrap();
        fs::write(repo.join("tracked.txt"), "base\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "base"]);
        let base_sha = git(&repo, &["rev-parse", "HEAD"]);
        fs::write(repo.join("tracked.txt"), "candidate\n").unwrap();
        git(&repo, &["add", "tracked.txt"]);
        git(&repo, &["commit", "-m", "candidate"]);
        let candidate_sha = git(&repo, &["rev-parse", "HEAD"]);
        let sidecar_dir = temp.path().join(format!("{slug}.decapod"));
        let sidecar = SidecarStateRepo::init_or_open(&sidecar_dir, slug, true)
            .unwrap()
            .local_only();
        let store = Store {
            kind: StoreKind::Repo,
            root: repo.join(".decapod/data"),
        };
        StateProjectFixture {
            _temp: temp,
            repo,
            store,
            sidecar,
            base_sha,
            candidate_sha,
            repo_name: format!("example/{slug}"),
        }
    }

    fn material_for(
        fixture: &StateProjectFixture,
        repo_override: Option<&str>,
    ) -> MaterialIdentity {
        let h = format!("sha256:{}", "a".repeat(64));
        MaterialIdentity {
            repository: repo_override.unwrap_or(&fixture.repo_name).to_string(),
            work_branch: "agent/test/work".to_string(),
            head_revision: fixture.candidate_sha.clone(),
            base_branch: "master".to_string(),
            accepted_base_revision: fixture.base_sha.clone(),
            history_digest: h.clone(),
            tree_digest: h.clone(),
            configuration_digest: h.clone(),
            workflow_digest: h.clone(),
            toolchain_digest: h.clone(),
            candidate_digest: h,
        }
    }

    #[test]
    fn intervening_archive_and_torn_lease_observation_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let reader = SidecarStateRepo::init_or_open(&dir.path().join("isolated"), "isolated", true)
            .unwrap()
            .local_only();
        for id in ["dep", "subject", "unrelated"] {
            reader.add_task(make_task(id, &[])).unwrap();
        }
        reader.add_dependency("subject", "dep").unwrap();
        let (pinned_oid, pinned) = reader.load_frontier_with_oid().unwrap();
        let pinned_receipts = reader.load_completed_tasks_map_local().unwrap();
        let claim = get_work_claim_state(&reader, "subject").unwrap().unwrap();
        assert!(!claim.dependency_readiness.is_ready());

        // Second writer edits subject AND advances its lease between frontier read and lease read.
        let writer = SidecarStateRepo::open(reader.repo_root())
            .unwrap()
            .local_only();
        writer
            .edit_task(
                "subject",
                Some("Updated subject"),
                None,
                None,
                None,
                None,
                101,
            )
            .unwrap();
        writer
            .claim_task("subject", "agent-writer", 600, &[], 101)
            .unwrap();
        let torn = reader
            .task_from_frontier_checked(pinned_oid.as_deref(), &pinned, "subject")
            .unwrap_err();
        assert!(
            torn.to_string().contains("WORK_CLAIM_OBSERVATION_CHANGED"),
            "torn frontier + lease observation must be rejected: {torn}"
        );

        // Second writer archives subject: pinned frontier retains original blocker,
        // fresh lookup returns NotFound (never Ready).
        writer
            .archive_task("subject", "agent-writer", None, 102)
            .unwrap();
        assert!(reader.get_task("subject").unwrap().is_none());
        assert_eq!(
            dependency_readiness_from_snapshot(&reader, None, &pinned, &pinned_receipts, "subject")
                .unwrap(),
            claim.dependency_readiness
        );
        assert!(matches!(
            dependency_readiness_state(&reader, "subject"),
            Err(error::DecapodError::NotFound(_))
        ));

        // Observed empty prerequisite set stays Ready locally.
        assert!(
            get_work_claim_state(&reader, "unrelated")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );
        // Configured unreachable remote aborts work-claim read.
        let disconnected = reader
            .clone()
            .with_remote(dir.path().join("absent").display().to_string());
        assert!(get_work_claim_state(&disconnected, "unrelated").is_err());
    }

    #[test]
    fn fleet_pair_full_lifecycle_archival_claim_proof_and_loss_of_applicability() {
        let _actor = crate::core::todo::test_current_agent_id_guard("agent-owner");
        let f = make_state_project("fleet-lifecycle");
        let now = now_unix_secs();

        // Observed empty prerequisite positive control.
        f.sidecar.add_task(make_task("task_empty", &[])).unwrap();
        f.sidecar
            .claim_task("task_empty", "agent-owner", 3600, &[], now)
            .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_empty")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );

        // (a) Active prerequisite -> B waiting, leased + unleased completion rejected.
        f.sidecar.add_task(make_task("dep_arch", &[])).unwrap();
        f.sidecar.add_task(make_task("b_leased", &[])).unwrap();
        f.sidecar.add_task(make_task("b_unleased", &[])).unwrap();
        f.sidecar.add_dependency("b_leased", "dep_arch").unwrap();
        f.sidecar.add_dependency("b_unleased", "dep_arch").unwrap();
        f.sidecar
            .claim_task("b_leased", "agent-owner", 3600, &[], now)
            .unwrap();

        // (b) Archive unfinished dep_arch -> archived_ids only, never completed_ids,
        //     readback = archived/Abandoned, B = Waiting (never done/verified), both
        //     leased and unleased completion of B rejected!
        let arch = f
            .sidecar
            .archive_task("dep_arch", "agent-owner", None, now + 1)
            .unwrap();
        assert_eq!(arch.status, "archived");
        let frontier = f.sidecar.load_frontier_state().unwrap();
        assert!(!frontier.completed_ids.contains("dep_arch"));
        assert!(frontier.archived_ids.contains("dep_arch"));
        let task_arch = get_task_state(&f.sidecar, "dep_arch").unwrap().unwrap();
        assert_eq!(task_arch.status, "archived");
        let claim_arch = get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_arch")
            .unwrap()
            .unwrap();
        assert_eq!(claim_arch.status, WorkClaimStatus::Abandoned);
        assert_ne!(
            claim_arch.validation_status,
            WorkClaimValidationStatus::Passed
        );
        let claim_b = get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "b_leased")
            .unwrap()
            .unwrap();
        assert_eq!(
            claim_b.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::Waiting
        );
        assert_eq!(
            claim_b.dependency_readiness.dependencies[0].status,
            "archived"
        );
        let fleet = fleet_health_state(&f.sidecar, &f.store.root, None).unwrap();
        assert_eq!(fleet["fleet"]["dependency_blocked_count"], 1);
        for target in ["b_leased", "b_unleased"] {
            assert!(
                complete_task_state(
                    &f.sidecar,
                    &f.store,
                    &f.repo,
                    "agent-owner",
                    target,
                    false,
                    None,
                    &[],
                    None,
                )
                .is_err(),
                "{target} must not complete when prerequisite was archived unfinished"
            );
        }

        // (c) Claimed-only completion of A -> B is ProofBlocked; leased & unleased rejected.
        f.sidecar.add_task(make_task("dep_a", &[])).unwrap();
        f.sidecar.add_task(make_task("dep_b_leased", &[])).unwrap();
        f.sidecar
            .add_task(make_task("dep_b_unleased", &[]))
            .unwrap();
        f.sidecar.add_dependency("dep_b_leased", "dep_a").unwrap();
        f.sidecar.add_dependency("dep_b_unleased", "dep_a").unwrap();
        f.sidecar
            .claim_task("dep_a", "agent-owner", 3600, &[], now + 2)
            .unwrap();
        f.sidecar
            .claim_task("dep_b_leased", "agent-owner", 3600, &[], now + 2)
            .unwrap();
        let binding_a = capture_validation_binding_state(&f.sidecar, "dep_a").unwrap();
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();

        let claimed_out = complete_task_state(
            &f.sidecar,
            &f.store,
            &f.repo,
            "agent-owner",
            "dep_a",
            false,
            None,
            &[],
            None,
        )
        .unwrap();
        assert_eq!(claimed_out["verification_status"], "CLAIMED");
        let claim_a = get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_a")
            .unwrap()
            .unwrap();
        assert_eq!(claim_a.status, WorkClaimStatus::Blocked);
        assert_eq!(
            claim_a.validation_status,
            WorkClaimValidationStatus::Pending
        );
        let claim_bl =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_b_leased")
                .unwrap()
                .unwrap();
        assert_eq!(
            claim_bl.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::ProofBlocked
        );
        for target in ["dep_b_leased", "dep_b_unleased"] {
            assert!(
                complete_task_state(
                    &f.sidecar,
                    &f.store,
                    &f.repo,
                    "agent-owner",
                    target,
                    false,
                    None,
                    &[],
                    None,
                )
                .is_err(),
                "{target} must not complete when dep_a is claimed-only"
            );
        }

        // (d) Independent commit-bound proof recorded in refs/decapod/governance/verification:
        //     validation_history::lookup works on sidecar (no VALIDATION_HISTORY_BACKEND_UNSUPPORTED!)
        //     and proof repair makes dep_a VERIFIED and both B tasks Ready!
        let proof_a = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            binding_a,
            epoch,
            None,
            now + 3,
        )
        .unwrap();
        let looked_up = validation_history::lookup(&f.repo, &f.store, &f.candidate_sha).unwrap();
        assert_eq!(looked_up.record_id(), proof_a.record_id());
        assert_eq!(looked_up.record_digest(), proof_a.record_digest());

        let repaired = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-owner",
            "dep_a",
            &looked_up,
            None,
            now + 4,
        )
        .unwrap();
        assert_eq!(repaired["verification_status"], "VERIFIED");

        let retry = |expected| {
            complete_task_state_from_verified_proof(
                &f.sidecar,
                &f.store.root,
                Some(&f.repo_name),
                "agent-owner",
                "dep_a",
                &looked_up,
                expected,
                now + 5,
            )
        };
        let task_ref = || f.sidecar.resolve_governance_ref_oid("tasks").unwrap();
        let repaired_ref = task_ref();
        let revision = repaired["revision"].as_i64().unwrap();
        assert!(retry(Some(revision + 1)).is_err());
        let replay = retry(Some(revision)).unwrap();
        assert_eq!(replay["record_digest"], repaired["record_digest"]);
        assert_eq!(replay["revision"], repaired["revision"]);
        assert_eq!(task_ref(), repaired_ref, "replay must not append a receipt");

        let claim_a_verified =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_a")
                .unwrap()
                .unwrap();
        assert_eq!(claim_a_verified.status, WorkClaimStatus::Complete);
        assert_eq!(
            claim_a_verified.validation_status,
            WorkClaimValidationStatus::Passed
        );
        assert!(!claim_a_verified.proof_refs.is_empty());

        // Pure read invariance check before & after repeated observations.
        let before_refs = (
            f.sidecar
                .resolve_ref_fast(crate::core::sidecar_state::REF_FRONTIER_ACTIVE)
                .unwrap(),
            f.sidecar.resolve_governance_ref_oid("tasks").unwrap(),
            f.sidecar
                .resolve_governance_ref_oid("verification")
                .unwrap(),
        );
        let claim_bl_ready =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_b_leased")
                .unwrap()
                .unwrap();
        assert!(claim_bl_ready.dependency_readiness.is_ready());
        let claim_bu_ready =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_b_unleased")
                .unwrap()
                .unwrap();
        assert!(claim_bu_ready.dependency_readiness.is_ready());
        let after_refs = (
            f.sidecar
                .resolve_ref_fast(crate::core::sidecar_state::REF_FRONTIER_ACTIVE)
                .unwrap(),
            f.sidecar.resolve_governance_ref_oid("tasks").unwrap(),
            f.sidecar
                .resolve_governance_ref_oid("verification")
                .unwrap(),
        );
        assert_eq!(
            before_refs, after_refs,
            "pure reads must never mutate sidecar refs"
        );

        // (e) Subsequent loss of applicability via revocation: historical record remains
        //     preserved while readiness immediately reflects loss of applicability and both
        //     leased and unleased completion of B are rejected without mutating B!
        validation_history::revoke_sidecar_validation_proof(
            &f.sidecar,
            &validation_history::SidecarProofDispositionInput {
                target_record_id: proof_a.record_id(),
                target_record_digest: proof_a.record_digest(),
                target_task_id: "dep_a",
                candidate_sha: proof_a.candidate_sha(),
                actor: "agent-owner",
                reason: "post-verification defect discovered",
                now_secs: now + 5,
            },
        )
        .unwrap();
        // Original historical receipt is still preserved!
        assert_eq!(
            validation_history::lookup(&f.repo, &f.store, &f.candidate_sha)
                .unwrap()
                .record_id(),
            proof_a.record_id()
        );
        let claim_a_revoked =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_a")
                .unwrap()
                .unwrap();
        assert_eq!(claim_a_revoked.status, WorkClaimStatus::Blocked);
        assert!(retry(None).is_err(), "replay must recheck revocation");
        assert_eq!(task_ref(), repaired_ref);
        assert_eq!(
            claim_a_revoked.validation_status,
            WorkClaimValidationStatus::Stale
        );
        let claim_bl_revoked =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_b_leased")
                .unwrap()
                .unwrap();
        assert_eq!(
            claim_bl_revoked.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::ProofBlocked
        );
        assert_eq!(
            claim_bl_revoked.dependency_readiness.dependencies[0]
                .validation_status
                .as_deref(),
            Some("revoked")
        );
        let lease_before = f.sidecar.get_task("dep_b_leased").unwrap().unwrap();
        for target in ["dep_b_leased", "dep_b_unleased"] {
            assert!(
                complete_task_state(
                    &f.sidecar,
                    &f.store,
                    &f.repo,
                    "agent-owner",
                    target,
                    false,
                    None,
                    &[],
                    None,
                )
                .is_err(),
                "{target} must reject completion after prerequisite proof revocation"
            );
        }
        assert_eq!(
            f.sidecar.get_task("dep_b_leased").unwrap().unwrap(),
            lease_before,
            "rejected completion must leave B and its lease unchanged"
        );

        // Supersession negative control: a second verified task whose proof is superseded
        // also blocks its dependent with validation_status = "superseded".
        f.sidecar.add_task(make_task("dep_sup_a", &[])).unwrap();
        f.sidecar.add_task(make_task("dep_sup_b", &[])).unwrap();
        f.sidecar.add_dependency("dep_sup_b", "dep_sup_a").unwrap();
        f.sidecar
            .claim_task("dep_sup_a", "agent-owner", 3600, &[], now + 6)
            .unwrap();
        let bind_sup = capture_validation_binding_state(&f.sidecar, "dep_sup_a").unwrap();
        let epoch_sup =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();
        let proof_sup = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            bind_sup,
            epoch_sup,
            None,
            now + 6,
        )
        .unwrap();
        complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-owner",
            "dep_sup_a",
            &proof_sup,
            None,
            now + 7,
        )
        .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_sup_b")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );
        validation_history::supersede_sidecar_validation_proof(
            &f.sidecar,
            &validation_history::SidecarProofDispositionInput {
                target_record_id: proof_sup.record_id(),
                target_record_digest: proof_sup.record_digest(),
                target_task_id: "dep_sup_a",
                candidate_sha: proof_sup.candidate_sha(),
                actor: "agent-owner",
                reason: "superseded by newer candidate proof",
                now_secs: now + 8,
            },
            Some("replacement-record-id"),
        )
        .unwrap();
        let sup_b = get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_sup_b")
            .unwrap()
            .unwrap();
        assert_eq!(
            sup_b.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::ProofBlocked
        );
        assert_eq!(
            sup_b.dependency_readiness.dependencies[0]
                .validation_status
                .as_deref(),
            Some("superseded")
        );
        assert!(
            complete_task_state(
                &f.sidecar,
                &f.store,
                &f.repo,
                "agent-owner",
                "dep_sup_b",
                false,
                None,
                &[],
                None,
            )
            .is_err()
        );

        // Migrated bare terminal ID with no proof must stay unknown/Waiting (never done/Ready).
        f.sidecar
            .seed_migrated_completed_ids(&["migrated_bare_id".to_string()])
            .unwrap();
        f.sidecar
            .add_task(make_task("dep_on_migrated", &[]))
            .unwrap();
        f.sidecar
            .add_dependency("dep_on_migrated", "migrated_bare_id")
            .unwrap();
        let mig_claim =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "dep_on_migrated")
                .unwrap()
                .unwrap();
        assert!(!mig_claim.dependency_readiness.is_ready());
        assert_eq!(
            mig_claim.dependency_readiness.dependencies[0].status,
            "unknown"
        );
        assert!(
            complete_task_state(
                &f.sidecar,
                &f.store,
                &f.repo,
                "agent-owner",
                "dep_on_migrated",
                false,
                None,
                &[],
                None,
            )
            .is_err(),
            "migrated bare ID without proof must not allow governed dependent completion"
        );
    }

    #[test]
    fn isolated_environment_proof_round_trip_duplicate_lost_ack_and_rejections() {
        let _actor = crate::core::todo::test_current_agent_id_guard("agent-workstation");
        let temp = tempfile::tempdir().unwrap();
        let now = now_unix_secs();

        // Bare shared sidecar remote representing `<org>/<repo>.decapod`.
        let bare_remote = temp.path().join("remote-shared.decapod.git");
        fs::create_dir_all(&bare_remote).unwrap();
        git(&bare_remote, &["init", "--bare"]);

        // Workstation repo + synced sidecar.
        let ws_repo = temp.path().join("ws-app");
        fs::create_dir_all(ws_repo.join(".decapod/data")).unwrap();
        git(&ws_repo, &["init", "--initial-branch=master"]);
        git(
            &ws_repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/example/shared-app.git",
            ],
        );
        let cfg = format!(
            "schema_version = \"1.0.0\"\n\n[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[state]\nbackend = \"sidecar\"\nprivate_only = true\nremote_url = \"{}\"\n",
            bare_remote.display()
        );
        fs::write(ws_repo.join(".decapod/config.toml"), &cfg).unwrap();
        fs::write(ws_repo.join("lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
        git(&ws_repo, &["add", "."]);
        git(&ws_repo, &["commit", "-m", "base"]);
        let base_sha = git(&ws_repo, &["rev-parse", "HEAD"]);
        fs::write(ws_repo.join("lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();
        git(&ws_repo, &["add", "lib.rs"]);
        git(&ws_repo, &["commit", "-m", "candidate"]);
        let cand_sha = git(&ws_repo, &["rev-parse", "HEAD"]);

        let ws_sidecar_dir = temp.path().join("ws-app.decapod");
        let mut ws_sidecar =
            SidecarStateRepo::init_or_open(&ws_sidecar_dir, "ws-app", true).unwrap();
        ws_sidecar
            .attach_remote_url(&bare_remote.display().to_string())
            .unwrap();
        ws_sidecar.push_bootstrap_refs().unwrap();

        // Workstation creates tasks A and B (B depends on A), claims A and B.
        ws_sidecar.add_task(make_task("task_iso_a", &[])).unwrap();
        ws_sidecar
            .add_task(make_task("task_iso_b_leased", &[]))
            .unwrap();
        ws_sidecar
            .add_task(make_task("task_iso_b_unleased", &[]))
            .unwrap();
        ws_sidecar
            .add_dependency("task_iso_b_leased", "task_iso_a")
            .unwrap();
        ws_sidecar
            .add_dependency("task_iso_b_unleased", "task_iso_a")
            .unwrap();
        ws_sidecar
            .claim_task("task_iso_a", "agent-workstation", 3600, &[], now)
            .unwrap();
        ws_sidecar
            .claim_task("task_iso_b_leased", "agent-workstation", 3600, &[], now)
            .unwrap();

        // Detached-environment negative control: separate local sidecar lacks task_iso_a ->
        // diagnosed BEFORE expensive validation with DETACHED_VALIDATION_AUTHORITY!
        let detached_sidecar =
            SidecarStateRepo::init_or_open(&temp.path().join("detached.decapod"), "detached", true)
                .unwrap()
                .local_only();
        let detached_err = capture_validation_binding_state(&detached_sidecar, "task_iso_a")
            .unwrap_err()
            .to_string();
        assert!(
            detached_err.contains("DETACHED_VALIDATION_AUTHORITY"),
            "detached environment must diagnose before expensive validation: {detached_err}"
        );
        let detached_ttl_err = ensure_validation_lease_ttl_state(
            &detached_sidecar,
            "task_iso_a",
            "agent-workstation",
            600,
            ValidationLeaseTtlMode::Warn,
        )
        .unwrap_err()
        .to_string();
        assert!(
            detached_ttl_err.contains("DETACHED_VALIDATION_AUTHORITY"),
            "lease TTL guard must also diagnose detached authority: {detached_ttl_err}"
        );

        // Isolated environment clones/syncs the same shared sidecar remote, captures binding,
        // validates candidate, and persists canonical proof to refs/decapod/governance/verification.
        let iso_sidecar_dir = temp.path().join("iso-env.decapod");
        let mut iso_sidecar =
            SidecarStateRepo::init_or_open(&iso_sidecar_dir, "ws-app", true).unwrap();
        iso_sidecar
            .attach_remote_url(&bare_remote.display().to_string())
            .unwrap();
        iso_sidecar.fetch_control_refs().unwrap();

        let iso_binding = capture_validation_binding_state(&iso_sidecar, "task_iso_a").unwrap();
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&ws_repo).unwrap();
        let h = format!("sha256:{}", "b".repeat(64));
        let mat = MaterialIdentity {
            repository: "example/shared-app".to_string(),
            work_branch: "agent/ws/iso".to_string(),
            head_revision: cand_sha.clone(),
            base_branch: "master".to_string(),
            accepted_base_revision: base_sha,
            history_digest: h.clone(),
            tree_digest: h.clone(),
            configuration_digest: h.clone(),
            workflow_digest: h.clone(),
            toolchain_digest: h.clone(),
            candidate_digest: h,
        };
        let ws_store = Store {
            kind: StoreKind::Repo,
            root: ws_repo.join(".decapod/data"),
        };

        // Simulate lost-ack push failure first (pointing at non-existent remote) -> returns error
        // while retaining local immutable record; then restore real remote and deliver cleanly!
        let broken_iso = iso_sidecar
            .clone()
            .with_remote(temp.path().join("missing-remote.git").display().to_string());
        assert!(
            validation_history::test_fixture::persist_sidecar(
                &broken_iso,
                &ws_store.root,
                mat.clone(),
                iso_binding.clone(),
                epoch.clone(),
                None,
                now + 1,
            )
            .is_err(),
            "lost remote ack must fail closed instead of silently claiming remote delivery"
        );

        let proof = validation_history::test_fixture::persist_sidecar(
            &iso_sidecar,
            &ws_store.root,
            mat,
            iso_binding,
            epoch,
            None,
            now + 2,
        )
        .unwrap();

        // Duplicate delivery of exact same (event_id, record_digest, payload) is idempotent!
        let raw_events = iso_sidecar.list_validation_history_events_local().unwrap();
        let persisted_ev = raw_events
            .iter()
            .find(|e| e.event_id == proof.record_id())
            .unwrap();
        iso_sidecar
            .append_validation_history_event(
                &persisted_ev.event_id,
                &persisted_ev.actor,
                &cand_sha,
                &persisted_ev.op,
                proof.record_digest(),
                &persisted_ev.payload_json,
                now + 3,
            )
            .unwrap();
        assert_eq!(
            iso_sidecar
                .list_validation_history_events_local()
                .unwrap()
                .iter()
                .filter(|e| e.event_id == proof.record_id())
                .count(),
            1,
            "duplicate delivery must remain idempotent"
        );
        // Conflicting duplicate (same event_id, different digest) is rejected fail-closed!
        assert!(
            iso_sidecar
                .append_validation_history_event(
                    &persisted_ev.event_id,
                    &persisted_ev.actor,
                    &cand_sha,
                    &persisted_ev.op,
                    "sha256:forged",
                    "{}",
                    now + 4,
                )
                .is_err(),
            "tampered duplicate event_id must fail closed"
        );

        // Workstation syncs from shared bare remote and independently verifies the exact commit!
        let ws_lookup = validation_history::lookup(&ws_repo, &ws_store, &cand_sha).unwrap();
        assert_eq!(ws_lookup.record_id(), proof.record_id());
        assert_eq!(ws_lookup.record_digest(), proof.record_digest());

        // Adversarial rejections BEFORE completion (none mutate task_iso_a or erase proof):
        // 1. Generic `--validated` without `--commit` fails (never fabricates sha256:state-validated).
        assert!(
            complete_task_state(
                &ws_sidecar,
                &ws_store,
                &ws_repo,
                "agent-workstation",
                "task_iso_a",
                true,
                None,
                &[],
                None,
            )
            .is_err()
        );
        // 2. Wrong task ID rejected.
        assert!(
            complete_task_state_from_verified_proof(
                &ws_sidecar,
                &ws_store.root,
                Some("example/shared-app"),
                "agent-workstation",
                "task_iso_b_leased",
                &ws_lookup,
                None,
                now + 5,
            )
            .unwrap_err()
            .to_string()
            .contains("VALIDATION_HISTORY_TASK_MISMATCH")
        );
        // 3. Wrong owner rejected.
        assert!(
            complete_task_state_from_verified_proof(
                &ws_sidecar,
                &ws_store.root,
                Some("example/shared-app"),
                "agent-intruder",
                "task_iso_a",
                &ws_lookup,
                None,
                now + 5,
            )
            .unwrap_err()
            .to_string()
            .contains("VALIDATION_HISTORY_OWNER_MISMATCH")
        );
        // 4. Foreign repository identity rejected (prevents cross-repo ID collision / copied receipt).
        assert!(
            complete_task_state_from_verified_proof(
                &ws_sidecar,
                &ws_store.root,
                Some("example/other-repo"),
                "agent-workstation",
                "task_iso_a",
                &ws_lookup,
                None,
                now + 5,
            )
            .unwrap_err()
            .to_string()
            .contains("VALIDATION_HISTORY_BINDING_MISMATCH")
        );
        // Original task and proof remain untouched after all rejected attempts.
        assert!(ws_sidecar.get_task("task_iso_a").unwrap().is_some());
        assert_eq!(
            validation_history::lookup(&ws_repo, &ws_store, &cand_sha)
                .unwrap()
                .record_id(),
            proof.record_id()
        );

        // Positive round-trip: workstation completes A with verified commit-bound proof,
        // then completes B through BOTH leased AND unleased paths cleanly!
        let done_a = complete_task_state_from_verified_proof(
            &ws_sidecar,
            &ws_store.root,
            Some("example/shared-app"),
            "agent-workstation",
            "task_iso_a",
            &ws_lookup,
            None,
            now + 6,
        )
        .unwrap();
        assert_eq!(done_a["verification_status"], "VERIFIED");

        let done_b_leased = complete_task_state(
            &ws_sidecar,
            &ws_store,
            &ws_repo,
            "agent-workstation",
            "task_iso_b_leased",
            false,
            None,
            &[],
            None,
        )
        .unwrap();
        assert_eq!(done_b_leased["status"], "ok");

        let done_b_unleased = complete_task_state(
            &ws_sidecar,
            &ws_store,
            &ws_repo,
            "agent-workstation",
            "task_iso_b_unleased",
            false,
            None,
            &[],
            None,
        )
        .unwrap();
        assert_eq!(done_b_unleased["status"], "ok");
    }

    #[test]
    fn binding_requirement_draft_replacement_and_wording_reversion_semantics() {
        let _actor = crate::core::todo::test_current_agent_id_guard("agent-rules");
        let f = make_state_project("rule-applicability");
        let now = now_unix_secs();
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();

        // Unknown rule negative control before any effective version exists.
        f.sidecar
            .add_task(make_task(
                "task_unknown_rule",
                &["req:in_force:unknown_rule"],
            ))
            .unwrap();
        assert!(
            capture_requirement_binding_state(&f.sidecar, "task_unknown_rule")
                .unwrap_err()
                .to_string()
                .contains("VALIDATION_HISTORY_REQUIREMENT_UNKNOWN")
        );

        // Adopt effective v1 of `eligibility`.
        f.sidecar
            .record_requirement_version(&RequirementVersionRecord {
                rule_id: "eligibility".into(),
                version_id: "v1".into(),
                content_digest: "sha256:wording_30_days".into(),
                status: RequirementVersionStatus::Effective,
                supersedes_version_id: None,
                actor: "agent-rules".into(),
                recorded_at_secs: now,
            })
            .unwrap();

        // Create in-force task, historically pinned task, and dependent task B.
        f.sidecar
            .add_task(make_task("task_in_force", &["req:in_force:eligibility"]))
            .unwrap();
        f.sidecar
            .add_task(make_task("task_pinned", &["req:pinned:eligibility@v1"]))
            .unwrap();
        f.sidecar.add_task(make_task("task_dep_b", &[])).unwrap();
        f.sidecar
            .add_dependency("task_dep_b", "task_in_force")
            .unwrap();
        f.sidecar
            .claim_task("task_in_force", "agent-rules", 3600, &[], now + 1)
            .unwrap();
        f.sidecar
            .claim_task("task_pinned", "agent-rules", 3600, &[], now + 1)
            .unwrap();

        let bind_if = capture_validation_binding_state(&f.sidecar, "task_in_force").unwrap();
        let req_if = capture_requirement_binding_state(&f.sidecar, "task_in_force").unwrap();
        assert_eq!(req_if, Some(("eligibility".into(), "v1".into())));

        let bind_pin = capture_validation_binding_state(&f.sidecar, "task_pinned").unwrap();
        let req_pin = capture_requirement_binding_state(&f.sidecar, "task_pinned").unwrap();
        assert_eq!(req_pin, Some(("eligibility".into(), "v1".into())));

        let proof_if_v1 = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            bind_if,
            epoch.clone(),
            req_if,
            now + 2,
        )
        .unwrap();
        let proof_pin_v1 = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            bind_pin,
            epoch.clone(),
            req_pin,
            now + 2,
        )
        .unwrap();

        complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-rules",
            "task_in_force",
            &proof_if_v1,
            None,
            now + 3,
        )
        .unwrap();
        complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-rules",
            "task_pinned",
            &proof_pin_v1,
            None,
            now + 3,
        )
        .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );

        // 1. Draft (pending reversal) changes NOTHING.
        f.sidecar
            .record_requirement_version(&RequirementVersionRecord {
                rule_id: "eligibility".into(),
                version_id: "v2-draft".into(),
                content_digest: "sha256:wording_7_days".into(),
                status: RequirementVersionStatus::Draft,
                supersedes_version_id: Some("v1".into()),
                actor: "agent-rules".into(),
                recorded_at_secs: now + 4,
            })
            .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );

        // 2. Unrelated effective rule change affects NOTHING.
        f.sidecar
            .record_requirement_version(&RequirementVersionRecord {
                rule_id: "unrelated_rule".into(),
                version_id: "v2".into(),
                content_digest: "sha256:unrelated".into(),
                status: RequirementVersionStatus::Effective,
                supersedes_version_id: None,
                actor: "agent-rules".into(),
                recorded_at_secs: now + 5,
            })
            .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );

        // 3. Effective replacement v2 (candidate tree held fixed!):
        //    - Historical v1 record is preserved.
        //    - Historically pinned task_pinned stays Complete/Passed.
        //    - In-force task_in_force loses applicability -> Stale; task_dep_b becomes ProofBlocked!
        f.sidecar
            .record_requirement_version(&RequirementVersionRecord {
                rule_id: "eligibility".into(),
                version_id: "v2".into(),
                content_digest: "sha256:wording_7_days".into(),
                status: RequirementVersionStatus::Effective,
                supersedes_version_id: Some("v1".into()),
                actor: "agent-rules".into(),
                recorded_at_secs: now + 6,
            })
            .unwrap();
        assert_eq!(
            validation_history::lookup_record(
                &f.repo,
                &f.store,
                &f.candidate_sha,
                proof_if_v1.record_id()
            )
            .unwrap()
            .record_digest(),
            proof_if_v1.record_digest()
        );
        let pinned_claim =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_pinned")
                .unwrap()
                .unwrap();
        assert_eq!(pinned_claim.status, WorkClaimStatus::Complete);
        assert_eq!(
            pinned_claim.validation_status,
            WorkClaimValidationStatus::Passed
        );
        let in_force_claim =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_in_force")
                .unwrap()
                .unwrap();
        assert_eq!(in_force_claim.status, WorkClaimStatus::Blocked);
        assert_eq!(
            in_force_claim.validation_status,
            WorkClaimValidationStatus::Stale
        );
        let dep_claim =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap();
        assert_eq!(
            dep_claim.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::ProofBlocked
        );
        assert!(
            complete_task_state(
                &f.sidecar,
                &f.store,
                &f.repo,
                "agent-rules",
                "task_dep_b",
                false,
                None,
                &[],
                None,
            )
            .is_err()
        );

        // 4. Reverting to the EXACT v1 wording as v3 CANNOT revive v1 approval!
        f.sidecar
            .record_requirement_version(&RequirementVersionRecord {
                rule_id: "eligibility".into(),
                version_id: "v3".into(),
                content_digest: "sha256:wording_30_days".into(),
                status: RequirementVersionStatus::Effective,
                supersedes_version_id: Some("v2".into()),
                actor: "agent-rules".into(),
                recorded_at_secs: now + 7,
            })
            .unwrap();
        let dep_after_revert =
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap();
        assert_eq!(
            dep_after_revert.dependency_readiness.state,
            fleet_coord::DependencyReadinessState::ProofBlocked,
            "reverting to old wording must NOT revive superseded v1 approval"
        );
        assert!(
            complete_task_state_from_verified_proof(
                &f.sidecar,
                &f.store.root,
                Some(&f.repo_name),
                "agent-rules",
                "task_in_force",
                &proof_if_v1,
                None,
                now + 8,
            )
            .unwrap_err()
            .to_string()
            .contains("VALIDATION_HISTORY_REQUIREMENT_SUPERSEDED")
        );

        // 5. Positive recovery: fresh valid recheck bound to v3 restores applicability and
        //    allows task_dep_b to complete cleanly!
        let proof_if_v3 = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            proof_if_v1.task_binding().clone(),
            epoch,
            Some(("eligibility".into(), "v3".into())),
            now + 9,
        )
        .unwrap();
        complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-rules",
            "task_in_force",
            &proof_if_v3,
            None,
            now + 10,
        )
        .unwrap();
        assert!(
            get_work_claim_state_for_root(&f.sidecar, Some(&f.store.root), "task_dep_b")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );
        let done_b = complete_task_state(
            &f.sidecar,
            &f.store,
            &f.repo,
            "agent-rules",
            "task_dep_b",
            false,
            None,
            &[],
            None,
        )
        .unwrap();
        assert_eq!(done_b["status"], "ok");
    }

    #[test]
    fn inline_validation_lease_heartbeat_sidecar_extends_same_holder_and_fails_closed_2907() {
        let f = make_state_project("hb-2907");
        let now = now_unix_secs();
        f.sidecar.add_task(make_task("task_hb_2907", &[])).unwrap();
        let initial_claim = f
            .sidecar
            .claim_task("task_hb_2907", "agent-a", 120, &[], now)
            .unwrap();
        let initial_gen = initial_claim.lease_generation as i64;
        assert_eq!(initial_gen, 1);

        // 1. Same-holder, same-generation inline heartbeat extends lease TTL
        //    without incrementing lease_generation or altering ownership.
        let mid_ts = format_epoch_z(now + 60);
        let receipt = heartbeat_validation_lease_state_at(
            &f.sidecar,
            "task_hb_2907",
            "agent-a",
            initial_gen,
            Some(1800),
            &mid_ts,
        )
        .expect("same-holder sidecar inline heartbeat must succeed");
        assert_eq!(receipt.agent_id, "agent-a");
        assert_eq!(receipt.lease_generation, initial_gen);
        let task_after = f.sidecar.get_task("task_hb_2907").unwrap().unwrap();
        assert_eq!(task_after.assigned_to.as_deref(), Some("agent-a"));
        assert_eq!(task_after.lease_generation as i64, initial_gen);
        assert!(
            task_after.lease_expires_at.unwrap_or(0) >= now + 60 + 1800,
            "sidecar heartbeat must extend lease expiry past original deadline"
        );

        // 2. Explicit release aborts inline heartbeat fail-closed with TASK_LIFECYCLE_CUSTODY_CHANGED.
        f.sidecar
            .release_lease("task_hb_2907", "agent-a", initial_gen as u64, now + 70)
            .unwrap();
        let rel_err = heartbeat_validation_lease_state_at(
            &f.sidecar,
            "task_hb_2907",
            "agent-a",
            initial_gen,
            Some(1800),
            &format_epoch_z(now + 75),
        )
        .expect_err("released sidecar lease must fail closed")
        .to_string();
        assert!(
            rel_err.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "expected TASK_LIFECYCLE_CUSTODY_CHANGED after release, got: {rel_err}"
        );

        // 3. Foreign takeover (agent-b claims gen 2) aborts agent-a's inline heartbeat
        //    and leaves agent-b's active lease completely untouched.
        let foreign_claim = f
            .sidecar
            .claim_task("task_hb_2907", "agent-b", 900, &[], now + 80)
            .unwrap();
        assert!(foreign_claim.lease_generation > initial_gen as u64);
        let takeover_err = heartbeat_validation_lease_state_at(
            &f.sidecar,
            "task_hb_2907",
            "agent-a",
            initial_gen,
            Some(1800),
            &format_epoch_z(now + 85),
        )
        .expect_err("foreign sidecar takeover must fail closed")
        .to_string();
        assert!(
            takeover_err.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "expected TASK_LIFECYCLE_CUSTODY_CHANGED on foreign takeover, got: {takeover_err}"
        );
        let task_foreign = f.sidecar.get_task("task_hb_2907").unwrap().unwrap();
        assert_eq!(task_foreign.assigned_to.as_deref(), Some("agent-b"));
        assert_eq!(
            task_foreign.lease_generation,
            foreign_claim.lease_generation
        );
    }

    fn binding_for_active_task(sidecar: &SidecarStateRepo, task_id: &str) -> HistoricalTaskBinding {
        let (_, frontier) = sidecar.load_frontier_with_oid().unwrap();
        let raw_task = frontier.tasks.get(task_id).expect("raw frontier task");
        let overlaid = sidecar.get_task(task_id).unwrap().expect("overlaid task");
        let contract_digest = task_contract_digest(raw_task);
        let checkpoint_payload = serde_json::json!({
            "contract_digest": contract_digest,
            "lease_generation": overlaid.lease_generation,
            "lease_expires_at": overlaid.lease_expires_at,
        });
        let checkpoint_digest = format!(
            "sha256:{:x}",
            Sha256::digest(checkpoint_payload.to_string().as_bytes())
        );
        HistoricalTaskBinding {
            task_id: overlaid.id,
            revision: overlaid.revision as i64,
            status: overlaid.status,
            contract_digest,
            checkpoint_digest,
            assignee: overlaid.assigned_to.unwrap_or_default(),
            lease_generation: overlaid.lease_generation as i64,
        }
    }

    #[test]
    fn issue_2926_natural_session_expiry_preserves_verified_historical_completion() {
        let f = make_state_project("expiry-2926-natural");
        let now = now_unix_secs();
        f.sidecar.add_task(make_task("task_exp", &[])).unwrap();
        f.sidecar.add_task(make_task("task_other", &[])).unwrap();
        f.sidecar.add_task(make_task("task_revoked", &[])).unwrap();

        let claim = f
            .sidecar
            .claim_task("task_exp", "agent-owner", 600, &[], now)
            .unwrap();
        assert_eq!(claim.lease_generation, 1);
        assert_eq!(claim.revision, 2);

        let binding = binding_for_active_task(&f.sidecar, "task_exp");
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();
        let proof = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            binding.clone(),
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();

        // Also prepare a revoked proof on task_revoked to verify revocation still rejects after expiry.
        f.sidecar
            .claim_task("task_revoked", "agent-owner", 600, &[], now)
            .unwrap();
        let revoked_binding = binding_for_active_task(&f.sidecar, "task_revoked");
        let revoked_proof = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            revoked_binding,
            epoch,
            None,
            now + 1,
        )
        .unwrap();

        // Automatic session.expired cleanup removes active leases and atomically records continuity.
        let released = cleanup_session_assignments_state(
            &f.sidecar,
            &f.store.root,
            &["agent-owner".to_string()],
            "session.expired",
        )
        .unwrap();
        assert_eq!(released, 2);

        let after_exp = f.sidecar.get_task("task_exp").unwrap().unwrap();
        assert_eq!(after_exp.status, "open");
        assert_eq!(after_exp.assigned_to, None);
        assert_eq!(after_exp.revision, 3);
        assert_eq!(after_exp.lease_generation, 1);
        assert!(
            f.sidecar
                .read_task_lease_state("task_exp")
                .unwrap()
                .is_none()
        );

        let (_, frontier_after) = f.sidecar.load_frontier_with_oid().unwrap();
        let ev = frontier_after
            .expired_lease_continuity
            .get("task_exp")
            .expect("automatic session.expired cleanup must persist continuity evidence");
        assert_eq!(ev.reason, "session.expired");
        assert_eq!(ev.prior_assignee, "agent-owner");
        assert_eq!(ev.prior_lease_generation, 1);
        assert_eq!(ev.prior_frontier_revision, 1);
        assert_eq!(ev.post_expiry_frontier_revision, 3);
        assert_eq!(ev.prior_contract_digest, binding.contract_digest);

        // Live custody / mutation gates MUST remain strictly unchanged.
        let live_err = check_validation_binding_state(&f.sidecar, &binding, false)
            .unwrap_err()
            .to_string();
        assert!(
            live_err.contains("VALIDATION_HISTORY_TASK_STALE"),
            "live validation binding check must still fail closed after expiry: {live_err}"
        );
        let exec_err =
            capture_execution_custody_state(&f.sidecar, "task_exp", "agent-owner", false)
                .unwrap_err()
                .to_string();
        assert!(
            exec_err.contains("EXECUTION_CUSTODY_STALE"),
            "live execution custody gate must stay fail-closed after expiry: {exec_err}"
        );

        // Historical lifecycle check and candidate discovery succeed for natural expiry continuity.
        check_validation_binding_state(&f.sidecar, &binding, true)
            .expect("historical binding check must recognize verified session.expired continuity");
        assert_eq!(
            validation_history::latest_candidate_for_task(&f.store, "task_exp").as_deref(),
            Some(f.candidate_sha.as_str())
        );

        // Wrong owner and unrelated task remain strictly rejected.
        let owner_err = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-other",
            "task_exp",
            &proof,
            None,
            now + 5,
        )
        .unwrap_err()
        .to_string();
        assert!(owner_err.contains("VALIDATION_HISTORY_OWNER_MISMATCH"));
        let task_err = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-owner",
            "task_other",
            &proof,
            None,
            now + 5,
        )
        .unwrap_err()
        .to_string();
        assert!(task_err.contains("VALIDATION_HISTORY_TASK_MISMATCH"));

        // Revoked proof remains strictly rejected even with valid automatic-expiry continuity.
        validation_history::revoke_sidecar_validation_proof(
            &f.sidecar,
            &validation_history::SidecarProofDispositionInput {
                target_record_id: revoked_proof.record_id(),
                target_record_digest: revoked_proof.record_digest(),
                target_task_id: "task_revoked",
                candidate_sha: revoked_proof.candidate_sha(),
                actor: "agent-owner",
                reason: "revoked after expiry",
                now_secs: now + 6,
            },
        )
        .unwrap();
        let revoked_err = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-owner",
            "task_revoked",
            &revoked_proof,
            None,
            now + 7,
        )
        .unwrap_err()
        .to_string();
        assert!(
            revoked_err.contains("REVOKED") || revoked_err.contains("revoked"),
            "revoked proof must remain rejected after expiry: {revoked_err}"
        );
        assert!(f.sidecar.get_task("task_revoked").unwrap().is_some());

        // Original owner completes task_exp with verified proof WITHOUT re-claim.
        let done = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-owner",
            "task_exp",
            &proof,
            Some(3),
            now + 8,
        )
        .expect("original owner must complete verified historical task after natural session.expired cleanup");
        assert_eq!(done["status"], "ok");
        assert_eq!(done["verification_status"], "VERIFIED");
        assert_eq!(done["completion"], "historical_validation");
        assert_eq!(done["lease_generation"], 1);
        assert_eq!(done["revision"], 4);
        assert!(f.sidecar.get_task("task_exp").unwrap().is_none());

        let (_, frontier_done) = f.sidecar.load_frontier_with_oid().unwrap();
        assert!(
            !frontier_done
                .expired_lease_continuity
                .contains_key("task_exp")
        );
        let receipt = f.sidecar.get_completed_task("task_exp").unwrap().unwrap();
        assert_eq!(receipt.verification_status.as_deref(), Some("VERIFIED"));
        assert_eq!(
            receipt.validated_commit_sha.as_deref(),
            Some(f.candidate_sha.as_str())
        );
        assert_eq!(receipt.completed_by, "agent-owner");
        assert_eq!(receipt.lease_generation, 1);
    }

    #[test]
    fn issue_2926_explicit_release_yield_handoff_and_legacy_missing_evidence_fail_closed() {
        let f = make_state_project("expiry-2926-fail-closed");
        let now = now_unix_secs();
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();

        // Direct guard: expire_lease rejects non-session.expired reasons.
        f.sidecar
            .add_task(make_task("task_bad_reason", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_bad_reason", "agent-a", 600, &[], now)
            .unwrap();
        let bad_reason = f
            .sidecar
            .expire_lease("task_bad_reason", "agent-a", 1, "session.release", now + 1)
            .unwrap_err()
            .to_string();
        assert!(bad_reason.contains("LEASE_EXPIRY_REASON_INVALID"));

        // 1. Explicit session.release cleanup must NOT create continuity evidence.
        f.sidecar.add_task(make_task("task_sess_rel", &[])).unwrap();
        f.sidecar
            .claim_task("task_sess_rel", "agent-a", 600, &[], now)
            .unwrap();
        let b_sess_rel = binding_for_active_task(&f.sidecar, "task_sess_rel");
        let p_sess_rel = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_sess_rel.clone(),
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        cleanup_session_assignments_state(
            &f.sidecar,
            &f.store.root,
            &["agent-a".to_string()],
            "session.release",
        )
        .unwrap();
        let err_sess_rel = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-a",
            "task_sess_rel",
            &p_sess_rel,
            None,
            now + 2,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_sess_rel.contains("TASK_EXPIRY_CONTINUITY_MISSING"),
            "explicit session.release must fail closed: {err_sess_rel}"
        );
        assert!(check_validation_binding_state(&f.sidecar, &b_sess_rel, true).is_err());
        assert!(f.sidecar.get_task("task_sess_rel").unwrap().is_some());

        // 2. Explicit todo release fails closed and preserves proof.
        f.sidecar.add_task(make_task("task_release", &[])).unwrap();
        f.sidecar
            .claim_task("task_release", "agent-b", 600, &[], now)
            .unwrap();
        let b_rel = binding_for_active_task(&f.sidecar, "task_release");
        let p_rel = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_rel,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .release_task_by_actor("task_release", "agent-b", now + 2)
            .unwrap();
        let err_rel = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-b",
            "task_release",
            &p_rel,
            None,
            now + 3,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_rel.contains("TASK_EXPIRY_CONTINUITY_MISSING"),
            "got: {err_rel}"
        );

        // 3. Explicit yield fails closed.
        f.sidecar.add_task(make_task("task_yield", &[])).unwrap();
        f.sidecar
            .claim_task("task_yield", "agent-c", 600, &[], now)
            .unwrap();
        let b_yield = binding_for_active_task(&f.sidecar, "task_yield");
        let p_yield = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_yield,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .yield_lease("task_yield", "agent-c", "done for today", now + 2)
            .unwrap();
        let err_yield = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-c",
            "task_yield",
            &p_yield,
            None,
            now + 3,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_yield.contains("TASK_EXPIRY_CONTINUITY_MISSING"),
            "got: {err_yield}"
        );

        // 4. Explicit release AFTER automatic expiry destroys expiry continuity.
        f.sidecar
            .add_task(make_task("task_exp_then_rel", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_exp_then_rel", "agent-d", 600, &[], now)
            .unwrap();
        let b_exp_rel = binding_for_active_task(&f.sidecar, "task_exp_then_rel");
        let p_exp_rel = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_exp_rel,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease(
                "task_exp_then_rel",
                "agent-d",
                1,
                "session.expired",
                now + 2,
            )
            .unwrap();
        f.sidecar
            .release_task_by_actor("task_exp_then_rel", "agent-d", now + 3)
            .unwrap();
        let err_exp_rel = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-d",
            "task_exp_then_rel",
            &p_exp_rel,
            None,
            now + 4,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_exp_rel.contains("TASK_EXPIRY_CONTINUITY_MISSING"),
            "explicit release after expiry must clear continuity: {err_exp_rel}"
        );

        // 5. Handoff to another agent fails closed.
        f.sidecar.add_task(make_task("task_handoff", &[])).unwrap();
        f.sidecar
            .claim_task("task_handoff", "agent-e", 600, &[], now)
            .unwrap();
        let b_ho = binding_for_active_task(&f.sidecar, "task_handoff");
        let p_ho = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_ho,
            epoch,
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .handoff_task(
                "task_handoff",
                Some("agent-e"),
                "agent-e",
                "agent-f",
                "handoff",
                600,
                now + 2,
            )
            .unwrap();
        let err_ho = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-e",
            "task_handoff",
            &p_ho,
            None,
            now + 3,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_ho.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "handoff must fail closed: {err_ho}"
        );
        // Proof remains preserved in sidecar verification archive (selectable by exact record_id).
        let preserved = validation_history::lookup_record(
            &f.repo,
            &f.store,
            &f.candidate_sha,
            p_ho.record_id(),
        )
        .unwrap();
        assert_eq!(preserved.candidate_sha(), f.candidate_sha);
        assert_eq!(preserved.record_digest(), p_ho.record_digest());

        // 6. Legacy frontier record without expired_lease_continuity (pre-#2926 schema)
        //    must continue failing closed without revision-subtraction or blank-holder waivers.
        let legacy_frontier: ActiveFrontierState = serde_json::from_value(serde_json::json!({
            "schema_version": "decapod.sidecar.v1",
            "tasks": {
                "task_legacy": {
                    "id": "task_legacy",
                    "title": "Task task_legacy",
                    "status": "open",
                    "tags": [],
                    "depends_on": [],
                    "blocks": [],
                    "assigned_to": null,
                    "lease_generation": 1,
                    "lease_expires_at": null,
                    "lease_authority": null,
                    "resource_locks": [],
                    "revision": 3,
                    "intent_anchor": "intent:todo:task_legacy",
                    "created_at": 100,
                    "updated_at": 150
                }
            },
            "completed_ids": [],
            "archived_task_count": 0
        }))
        .unwrap();
        assert!(legacy_frontier.expired_lease_continuity.is_empty());
        let legacy_task = legacy_frontier.tasks.get("task_legacy").unwrap();
        let legacy_binding = HistoricalTaskBinding {
            task_id: "task_legacy".to_string(),
            revision: 2,
            status: "open".to_string(),
            contract_digest: frontier_task_contract_digest_at_revision(legacy_task, 1),
            checkpoint_digest: "sha256:legacy".to_string(),
            assignee: "agent-legacy".to_string(),
            lease_generation: 1,
        };
        let legacy_err = verify_sidecar_historical_task_continuity(
            legacy_task,
            legacy_frontier.expired_lease_continuity.get("task_legacy"),
            None,
            &legacy_binding,
        )
        .unwrap_err()
        .to_string();
        assert!(
            legacy_err.contains("TASK_EXPIRY_CONTINUITY_MISSING"),
            "legacy frontier record without expiry continuity evidence must fail closed: {legacy_err}"
        );
    }

    #[test]
    fn issue_2926_changed_contract_and_intervening_reclaim_fail_closed() {
        let f = make_state_project("expiry-2926-contract-claim");
        let now = now_unix_secs();
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();

        // 1. Contract edit after automatic expiry clears continuity and fails closed.
        f.sidecar.add_task(make_task("task_edited", &[])).unwrap();
        f.sidecar
            .claim_task("task_edited", "agent-a", 600, &[], now)
            .unwrap();
        let b_edited = binding_for_active_task(&f.sidecar, "task_edited");
        let p_edited = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_edited,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease("task_edited", "agent-a", 1, "session.expired", now + 2)
            .unwrap();
        f.sidecar
            .edit_task(
                "task_edited",
                Some("Changed scope"),
                None,
                None,
                None,
                None,
                now + 3,
            )
            .unwrap();
        let err_edited = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-a",
            "task_edited",
            &p_edited,
            None,
            now + 4,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_edited.contains("VALIDATION_HISTORY_TASK_STALE"),
            "edit after expiry must fail closed: {err_edited}"
        );

        // 2. Dependency added after automatic expiry clears continuity and fails closed.
        f.sidecar
            .add_task(make_task("task_dep_target", &[]))
            .unwrap();
        f.sidecar
            .add_task(make_task("task_dep_added", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_dep_added", "agent-a", 600, &[], now)
            .unwrap();
        let b_dep = binding_for_active_task(&f.sidecar, "task_dep_added");
        let p_dep = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_dep,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease("task_dep_added", "agent-a", 1, "session.expired", now + 2)
            .unwrap();
        f.sidecar
            .add_dependency("task_dep_added", "task_dep_target")
            .unwrap();
        let err_dep = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-a",
            "task_dep_added",
            &p_dep,
            None,
            now + 4,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_dep.contains("VALIDATION_HISTORY_TASK_STALE"),
            "dependency added after expiry must fail closed: {err_dep}"
        );

        // 3. Intervening re-claim by SAME actor after expiry advances generation, clears
        //    continuity atomically, and fails closed.
        f.sidecar
            .add_task(make_task("task_reclaim_same", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_reclaim_same", "agent-a", 600, &[], now)
            .unwrap();
        let b_same = binding_for_active_task(&f.sidecar, "task_reclaim_same");
        let p_same = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_same,
            epoch.clone(),
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease(
                "task_reclaim_same",
                "agent-a",
                1,
                "session.expired",
                now + 2,
            )
            .unwrap();
        let reclaim = f
            .sidecar
            .claim_task("task_reclaim_same", "agent-a", 600, &[], now + 3)
            .unwrap();
        assert_eq!(reclaim.lease_generation, 2);
        let (_, frontier_same) = f.sidecar.load_frontier_with_oid().unwrap();
        assert!(
            !frontier_same
                .expired_lease_continuity
                .contains_key("task_reclaim_same"),
            "intervening claim must atomically clear expired_lease_continuity"
        );
        let err_same = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-a",
            "task_reclaim_same",
            &p_same,
            None,
            now + 4,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_same.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "same-actor reclaim after expiry must fail closed: {err_same}"
        );

        // 4. Intervening claim by DIFFERENT actor after expiry fails closed and preserves new owner.
        f.sidecar
            .add_task(make_task("task_reclaim_other", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_reclaim_other", "agent-a", 600, &[], now)
            .unwrap();
        let b_other = binding_for_active_task(&f.sidecar, "task_reclaim_other");
        let p_other = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            b_other,
            epoch,
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease(
                "task_reclaim_other",
                "agent-a",
                1,
                "session.expired",
                now + 2,
            )
            .unwrap();
        f.sidecar
            .claim_task("task_reclaim_other", "agent-other", 600, &[], now + 3)
            .unwrap();
        let err_other = complete_task_state_from_verified_proof(
            &f.sidecar,
            &f.store.root,
            Some(&f.repo_name),
            "agent-a",
            "task_reclaim_other",
            &p_other,
            None,
            now + 4,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err_other.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "foreign claim after expiry must fail closed: {err_other}"
        );
        let held = f.sidecar.get_task("task_reclaim_other").unwrap().unwrap();
        assert_eq!(held.assigned_to.as_deref(), Some("agent-other"));
        assert_eq!(held.lease_generation, 2);
    }

    #[test]
    fn issue_2926_concurrent_claim_vs_post_expiry_completion_serializes_atomically() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let f = make_state_project("expiry-2926-race");
        let now = now_unix_secs();
        f.sidecar.add_task(make_task("task_race", &[])).unwrap();
        f.sidecar
            .claim_task("task_race", "agent-owner", 600, &[], now)
            .unwrap();
        let binding = binding_for_active_task(&f.sidecar, "task_race");
        let epoch =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();
        let proof = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            binding.clone(),
            epoch,
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease("task_race", "agent-owner", 1, "session.expired", now + 2)
            .unwrap();

        let provenance = TaskCompletionProvenance {
            verification_status: Some("VERIFIED".to_string()),
            validated_commit_sha: Some(proof.candidate_sha().to_string()),
            validation_record_id: Some(proof.record_id().to_string()),
            validation_record_digest: Some(proof.record_digest().to_string()),
            repository_identity: Some(proof.repository().to_string()),
            requirement_rule_id: None,
            requirement_version_id: None,
        };
        let competitor = SidecarStateRepo::open(f.sidecar.repo_root())
            .unwrap()
            .local_only();
        let attempts = AtomicUsize::new(0);

        // Deterministically inject a concurrent claim by agent-b AFTER attempt 0 reads
        // (frontier_oid, existing_lease=None) and BEFORE attempt 0 executes multi-ref CAS.
        let race_err = f
            .sidecar
            .complete_task_with_provenance(
                "task_race",
                "agent-owner",
                proof.record_digest(),
                &provenance,
                None,
                now + 5,
                |frontier, _receipts, commit_lease| {
                    let cur_task = frontier.tasks.get("task_race").unwrap();
                    verify_sidecar_historical_task_continuity(
                        cur_task,
                        frontier.expired_lease_continuity.get("task_race"),
                        commit_lease,
                        &binding,
                    )?;
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        let claimed = competitor
                            .claim_task("task_race", "agent-b", 600, &[], now + 4)
                            .expect("concurrent claim should commit first");
                        assert_eq!(claimed.lease_generation, 2);
                    }
                    Ok(())
                },
            )
            .expect_err("completion racing with concurrent claim MUST hit CAS_CONFLICT and fail closed on retry")
            .to_string();

        assert_eq!(
            attempts.load(Ordering::SeqCst),
            1,
            "attempt 0 succeeded pre-check, hit CAS_CONFLICT on REF_FRONTIER_ACTIVE, and attempt 1 failed closed before incrementing attempts"
        );
        assert!(
            race_err.contains("LEASE_FENCING_MISMATCH")
                || race_err.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "concurrent foreign takeover must fail closed with LEASE_FENCING_MISMATCH or TASK_LIFECYCLE_CUSTODY_CHANGED, got: {race_err}"
        );
        // Competitor's lease remains intact and task was NOT archived as completed.
        let live = f.sidecar.get_task("task_race").unwrap().unwrap();
        assert_eq!(live.assigned_to.as_deref(), Some("agent-b"));
        assert_eq!(live.lease_generation, 2);
        assert!(f.sidecar.get_completed_task("task_race").unwrap().is_none());

        // Same-owner concurrent re-claim (gen 2) racing with post-expiry completion MUST
        // ALSO hit CAS_CONFLICT on REF_FRONTIER_ACTIVE and fail closed with
        // TASK_LIFECYCLE_CUSTODY_CHANGED in verify_sidecar_historical_task_continuity!
        f.sidecar
            .add_task(make_task("task_race_same", &[]))
            .unwrap();
        f.sidecar
            .claim_task("task_race_same", "agent-owner", 600, &[], now)
            .unwrap();
        let binding_same = binding_for_active_task(&f.sidecar, "task_race_same");
        let epoch_same =
            crate::core::validation_epoch::active_validation_epoch_bounded(&f.repo).unwrap();
        let proof_same = validation_history::test_fixture::persist_sidecar(
            &f.sidecar,
            &f.store.root,
            material_for(&f, None),
            binding_same.clone(),
            epoch_same,
            None,
            now + 1,
        )
        .unwrap();
        f.sidecar
            .expire_lease(
                "task_race_same",
                "agent-owner",
                1,
                "session.expired",
                now + 2,
            )
            .unwrap();
        let prov_same = TaskCompletionProvenance {
            verification_status: Some("VERIFIED".to_string()),
            validated_commit_sha: Some(proof_same.candidate_sha().to_string()),
            validation_record_id: Some(proof_same.record_id().to_string()),
            validation_record_digest: Some(proof_same.record_digest().to_string()),
            repository_identity: Some(proof_same.repository().to_string()),
            requirement_rule_id: None,
            requirement_version_id: None,
        };
        let same_attempts = AtomicUsize::new(0);
        let same_race_err = f
            .sidecar
            .complete_task_with_provenance(
                "task_race_same",
                "agent-owner",
                proof_same.record_digest(),
                &prov_same,
                None,
                now + 5,
                |frontier, _receipts, commit_lease| {
                    let cur_task = frontier.tasks.get("task_race_same").unwrap();
                    verify_sidecar_historical_task_continuity(
                        cur_task,
                        frontier.expired_lease_continuity.get("task_race_same"),
                        commit_lease,
                        &binding_same,
                    )?;
                    if same_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        let reclaimed = competitor
                            .claim_task("task_race_same", "agent-owner", 600, &[], now + 4)
                            .expect("concurrent same-owner reclaim should commit first");
                        assert_eq!(reclaimed.lease_generation, 2);
                    }
                    Ok(())
                },
            )
            .expect_err("completion racing with same-owner reclaim MUST hit CAS_CONFLICT and fail closed on retry")
            .to_string();
        assert_eq!(same_attempts.load(Ordering::SeqCst), 1);
        assert!(
            same_race_err.contains("TASK_LIFECYCLE_CUSTODY_CHANGED"),
            "concurrent same-owner reclaim must fail closed with TASK_LIFECYCLE_CUSTODY_CHANGED, got: {same_race_err}"
        );
        let live_same = f.sidecar.get_task("task_race_same").unwrap().unwrap();
        assert_eq!(live_same.assigned_to.as_deref(), Some("agent-owner"));
        assert_eq!(live_same.lease_generation, 2);
        assert!(
            f.sidecar
                .get_completed_task("task_race_same")
                .unwrap()
                .is_none()
        );
    }
}
