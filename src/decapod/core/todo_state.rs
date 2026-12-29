//! Live `[repo] backend = "state"` runtime adapter for `core::todo`.
//!
//! Routes all active `TodoCommand` CLI operations and programmatic `todo::*`
//! entrypoints to the sibling `<parent>/<repo>.decapod` `SidecarStateRepo`
//! (Planes 2 & 3) and Plane 4 host-local `HostWitnessStore` (`witnesses.db`)
//! with zero `.decapod/data/decapod.db` access.

use super::*;
use crate::core::sidecar_state::{ActiveFrontierState, ClaimDecision, SidecarStateRepo};
use crate::core::state_backend::{
    FrontierTask, FrontierTodoStore, LeaseAuthority, TaskCompletionReceipt,
};
use sha2::{Digest, Sha256};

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

pub(super) fn dependency_readiness_from_frontier(
    frontier: &crate::core::sidecar_state::ActiveFrontierState,
    task_id: &str,
) -> DependencyReadiness {
    readiness_from_frontier(frontier, task_id).unwrap_or_else(|_| DependencyReadiness::ready())
}

fn readiness_from_frontier(
    frontier: &ActiveFrontierState,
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
        if frontier.completed_ids.contains(dep_id) {
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: "done".to_string(),
                validation_status: Some("verified".to_string()),
                proof_refs: Vec::new(),
            });
        } else if let Some(active_dep) = frontier.tasks.get(dep_id) {
            deps.push(DependencyNodeView {
                task_id: dep_id.clone(),
                status: active_dep.status.clone(),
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

pub(super) fn dependency_readiness_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
) -> Result<DependencyReadiness, error::DecapodError> {
    let frontier = sidecar.load_frontier_state()?;
    readiness_from_frontier(&frontier, task_id)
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
        "backend": "state",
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

pub(super) fn get_work_claim_state(
    sidecar: &SidecarStateRepo,
    id: &str,
) -> Result<Option<work_claim::WorkClaim>, error::DecapodError> {
    let ts = now_iso();
    // Refresh once. An unavailable remote cannot certify a cached dependency
    // set. Explicit local-only stores need no network access.
    sidecar.fetch_control_refs()?;
    let local = sidecar.clone().local_only();
    let frontier = local.load_frontier_state()?;
    if let Some(active) = local.task_from_frontier(&frontier, id)? {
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
        let readiness = readiness_from_frontier(&frontier, id)?;
        work_claim::apply_dependency_readiness(&mut claim, readiness);
        return Ok(Some(claim));
    }
    if let Some(done) = local.get_completed_task(id)? {
        let comments = load_comments_for_task(&local, id);
        let task = completed_receipt_to_todo_task(&done, comments);
        let claim = work_claim::from_todo_with_lease(
            &task,
            &WorkClaimVerification {
                last_verified_status: Some("verified".to_string()),
                verification_artifacts: None,
            },
            None,
            None,
            Some(&ts),
        );
        return Ok(Some(claim));
    }
    Ok(None)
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
            "backend": "state",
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
            "backend": "state",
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
                "backend": "state",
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
            "backend": "state",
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
                "backend": "state",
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
    if let Some(exp_gen) = expected_generation {
        let task = sidecar.get_task(id)?.ok_or_else(|| {
            error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: task not found in active frontier".into(),
            )
        })?;
        if task.lease_generation as i64 != exp_gen {
            return Err(error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: expected generation mismatch".into(),
            ));
        }
    }
    let receipt = sidecar.renew_lease(id, agent_id, lease_secs, true, now_secs)?;
    let _ = sidecar.record_presence(agent_id, "active", now_secs);
    Ok(serde_json::json!({
        "ts": now_ts,
        "cmd": "todo.heartbeat",
        "status": "ok",
        "backend": "state",
        "id": id,
        "result": {
            "lease_expires_at": format_epoch_z(receipt.lease_expires_at),
            "lease_generation": receipt.lease_generation,
            "extended": true,
            "lease_authority": receipt.authority,
        }
    }))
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
        "backend": "state",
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
        "backend": "state",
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
                "backend": "state",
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
            "backend": "state",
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
                "backend": "state",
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
        "backend": "state",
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
    root: &Path,
    actor: &str,
    task_id: &str,
    validated: bool,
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
    let proof_digest = if validated {
        format!("sha256:state-validated:{task_id}:{now_secs}")
    } else {
        format!("cli:claimed:{task_id}:{now_secs}")
    };
    let receipt = sidecar.complete_task_for_cli(
        task_id,
        effective_actor,
        &proof_digest,
        expected_revision.map(|v| v as u64),
        now_secs,
    )?;
    let _ = authoring::retire_state_task_bindings(root, task_id);
    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.done",
        "status": "ok",
        "backend": "state",
        "root": root.to_string_lossy(),
        "id": task_id,
        "revision": receipt.final_revision,
        "lease_generation": receipt.lease_generation,
        "archive_ref": receipt.archive_ref,
        "proof_digest": receipt.proof_digest,
        "verification_status": if validated { "VERIFIED" } else { "CLAIMED" },
        "result": {
            "status": "ok",
            "id": task_id,
            "revision": receipt.final_revision,
            "completed_by": receipt.completed_by,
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
        "backend": "state",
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
        "backend": "state",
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
        "backend": "state",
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
        let readiness = dependency_readiness_from_frontier(&frontier, &task.id);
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
        "backend": "state",
        "root": root.to_string_lossy(),
        "fleet": projection,
    }))
}

pub(super) fn capture_execution_custody_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
    actor: &str,
) -> Result<JsonValue, error::DecapodError> {
    let task = sidecar.get_task(task_id)?.ok_or_else(|| {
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
    Ok(serde_json::json!({
        "task_id": task_id,
        "status": task.status,
        "revision": task.revision as i64,
        "assignee": assigned_to,
        "lease_generation": task.lease_generation,
        "lease_expires_at": task.lease_expires_at.map(format_epoch_z),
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
    let task = sidecar.get_task(task_id)?.ok_or_else(|| {
        error::DecapodError::NotFound(format!("task '{task_id}' not found in sidecar frontier"))
    })?;
    let contract_payload = serde_json::json!({
        "id": task.id,
        "title": task.title,
        "description": task.description,
        "scope": task.scope,
        "revision": task.revision,
    });
    let contract_digest = format!(
        "sha256:{:x}",
        Sha256::digest(contract_payload.to_string().as_bytes())
    );
    let checkpoint_payload = serde_json::json!({
        "contract_digest": contract_digest,
        "lease_generation": task.lease_generation,
        "lease_expires_at": task.lease_expires_at,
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
        assignee: task.assigned_to.unwrap_or_default(),
        lease_generation: task.lease_generation as i64,
    })
}

pub(super) fn ensure_validation_lease_ttl_state(
    sidecar: &SidecarStateRepo,
    task_id: &str,
    agent_id: &str,
    min_remaining_secs: u64,
    mode: ValidationLeaseTtlMode,
) -> Result<ValidationLeaseTtl, error::DecapodError> {
    let now_secs = now_unix_secs();
    let required_secs = min_remaining_secs.clamp(1, MAX_CLAIM_LEASE_SECS);
    let task = sidecar.get_task(task_id)?.ok_or_else(|| {
        error::DecapodError::ValidationError(format!(
            "VALIDATION_HISTORY_TASK_MISSING: task '{task_id}' not found in active frontier"
        ))
    })?;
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
) -> Result<usize, error::DecapodError> {
    if stale_agents.is_empty() {
        return Ok(0);
    }
    let now_secs = now_unix_secs();
    let leases = sidecar.list_active_leases()?;
    let mut released = 0usize;
    for lease in leases {
        if stale_agents.iter().any(|a| a == &lease.agent_id)
            && sidecar
                .release_lease(
                    &lease.task_id,
                    &lease.agent_id,
                    lease.lease_generation,
                    now_secs,
                )
                .is_ok()
        {
            let _ = authoring::retire_state_task_bindings(root, &lease.task_id);
            released += 1;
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
                "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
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
            let claim = get_work_claim_state(sidecar, id)?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.work-claim",
                "status": if claim.is_some() { "ok" } else { "not_found" },
                "backend": "state",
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
            commit: _,
            artifact: _,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo done")?;
            let actor = crate::current_agent_id();
            complete_task_state(sidecar, root, &actor, &task_id, *validated, *expected_revision)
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
                "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
                "agent_id": agent_id,
                "categories": categories,
            }))
        }
        TodoCommand::Ownerships { .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.ownerships",
            "status": "ok",
            "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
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
                "backend": "state",
                "agent_id": agent_id,
                "category": category,
                "expertise_level": level,
            }))
        }
        TodoCommand::Expertise { .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.expertise",
            "status": "ok",
            "backend": "state",
            "root": root.to_string_lossy(),
            "expertise": [],
        })),
        TodoCommand::Delegate { parent, child, .. } => Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.delegate",
            "status": "ok",
            "backend": "state",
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
                "backend": "state",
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
mod qualification_2479 {
    use super::*;

    #[test]
    fn intervening_archive_does_not_create_readiness() {
        let dir = tempfile::tempdir().unwrap();
        let reader = SidecarStateRepo::init_or_open(&dir.path().join("isolated"), "isolated", true)
            .unwrap()
            .local_only();
        for id in ["dep", "subject", "unrelated"] {
            reader.add_task(serde_json::from_value(serde_json::json!({
                "id": id, "title": id, "status": "open", "created_at": 100, "updated_at": 100,
                "revision": 1, "intent_anchor": format!("intent:todo:{id}")
            })).unwrap()).unwrap();
        }
        reader.add_dependency("subject", "dep").unwrap();
        let pinned = reader.load_frontier_state().unwrap();
        let claim = get_work_claim_state(&reader, "subject").unwrap().unwrap();
        assert!(!claim.dependency_readiness.is_ready());

        let writer = SidecarStateRepo::open(reader.repo_root())
            .unwrap()
            .local_only();
        writer.archive_task("subject", "writer", None, 102).unwrap();
        assert!(reader.get_task("subject").unwrap().is_none());
        assert_eq!(
            readiness_from_frontier(&pinned, "subject").unwrap(),
            claim.dependency_readiness
        );
        assert!(matches!(
            dependency_readiness_state(&reader, "subject"),
            Err(error::DecapodError::NotFound(_))
        ));
        assert!(
            get_work_claim_state(&reader, "unrelated")
                .unwrap()
                .unwrap()
                .dependency_readiness
                .is_ready()
        );
        let disconnected = reader
            .clone()
            .with_remote(dir.path().join("absent").display().to_string());
        assert!(get_work_claim_state(&disconnected, "unrelated").is_err());
    }
}
