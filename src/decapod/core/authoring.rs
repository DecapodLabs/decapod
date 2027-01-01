//! Host-local checkout admission, separate from repository-scoped task custody.
//! Cloud task profiles deliberately do not infer filesystem authority from paths.
use super::*;

pub const OWNERSHIP_KIND_DECAPOD_MANAGED: &str = "decapod_managed";
pub const OWNERSHIP_KIND_EXTERNALLY_PROVISIONED: &str = "externally_provisioned";
pub const CONTAINER_CANDIDATE_CUSTODY_FILENAME: &str = "decapod-container-candidate.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ContainerCandidateCustody {
    pub schema_version: String,
    pub workspace_path: String,
    pub repository_id: String,
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: i64,
    pub branch: String,
    pub candidate_sha: String,
    pub base_commit: String,
}

fn git_head_commit_oid(dir: &Path) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--verify", "HEAD^{commit}"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let oid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if oid.is_empty() { None } else { Some(oid) }
}

/// Host-side live claim verification for a local container candidate clone (#2706).
///
/// Strictly requires an active exclusive task claim owned by `agent` for `task_id`,
/// and denies any mismatched actor or branch against an existing live authoring binding.
pub fn verify_host_live_claim_for_candidate(
    repo: &Path,
    workspace: &Path,
    agent: &str,
    task_id: &str,
    branch: &str,
    candidate_sha: &str,
    base_commit: &str,
) -> Result<ContainerCandidateCustody, error::DecapodError> {
    if is_missing_or_unknown_actor(agent) {
        return Err(authoring_actor_required_error());
    }
    let task_id = task_id.trim();
    if task_id.is_empty()
        || branch.is_empty()
        || crate::core::workspace::is_branch_protected(branch)
        || !crate::core::workspace::branch_names_task(branch, task_id, "")
    {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "container candidate branch must name the claimed non-protected task",
        ));
    }
    let canonical_ws = fs::canonicalize(workspace).map_err(|_| {
        denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "container candidate workspace path cannot be canonicalized",
        )
    })?;
    let expected_git = fs::canonicalize(repo.join(".git")).map_err(|_| {
        denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "canonical repository .git directory is unavailable",
        )
    })?;
    let store_root = repo.join(".decapod/data");
    let broker = DbBroker::new(&store_root);

    let lease_generation = if broker.is_state()
        || crate::core::state_runtime::is_state_project(repo)
    {
        use crate::core::state_backend::FrontierTodoStore;
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(&store_root)?;
        let now_secs = now_unix_secs();
        let Some(task) = sidecar.get_task(task_id)? else {
            return Err(denied("AUTHORING_CUSTODY_STALE"));
        };
        let generation = task.lease_generation as i64;
        if task.assigned_to.as_deref() != Some(agent)
            || generation <= 0
            || !matches!(task.status.as_str(), "open" | "in_progress")
            || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
        {
            return Err(denied("AUTHORING_CUSTODY_STALE"));
        }
        if !super::todo_state::dependency_readiness_state(&sidecar, task_id)?.is_ready() {
            return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
        }
        for existing in state_list_authoring_bindings(&store_root)? {
            if existing.task_id == task_id
                && (existing.agent_id != agent
                    || existing.branch != branch
                    || existing.lease_generation != generation)
            {
                return Err(denied("AUTHORING_BINDING_STALE"));
            }
        }
        generation
    } else {
        let db_path = todo_db_path(&store_root);
        if !db_path.is_file() {
            return Err(denied_with_detail(
                "AUTHORING_EVIDENCE_UNAVAILABLE",
                "canonical task custody database is absent",
            ));
        }
        let now = now_iso();
        broker.with_conn(&db_path, agent, None, "authoring.candidate.verify", |conn| {
            if !conn.has_table("tasks")? {
                return Err(denied_with_detail(
                    "AUTHORING_EVIDENCE_UNAVAILABLE",
                    "canonical task custody schema is absent",
                ));
            }
            let (owner, generation, expiry, lifecycle, status): (
                String,
                i64,
                Option<String>,
                String,
                String,
            ) = conn
                .query_row(
                    "SELECT assigned_to,COALESCE(lease_generation,0),lease_expires_at,COALESCE(lease_lifecycle,''),status FROM tasks WHERE id=?1",
                    [task_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .ok_or_else(|| denied("AUTHORING_CUSTODY_STALE"))?;
            if owner != agent
                || generation <= 0
                || !matches!(status.as_str(), "open" | "in_progress")
                || !LeaseLifecycle::parse(Some(&lifecycle)).holds_exclusive_custody()
                || fleet_coord::lease_state(expiry.as_deref(), &now)
                    != fleet_coord::LeaseState::Active
            {
                return Err(denied("AUTHORING_CUSTODY_STALE"));
            }
            task_journal::check_execution_authority(conn, task_id)?;
            if !load_dependency_readiness(conn, task_id)?.is_ready() {
                return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
            }
            if conn.has_table("authoring_bindings")? {
                let existing: Option<(String, i64, String)> = conn
                    .query_row(
                        "SELECT agent_id, lease_generation, branch FROM authoring_bindings WHERE task_id = ?1 LIMIT 1",
                        [task_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if let Some((bound_agent, bound_gen, bound_branch)) = existing
                    && (bound_agent != agent || bound_gen != generation || bound_branch != branch)
                {
                    return Err(denied("AUTHORING_BINDING_STALE"));
                }
            }
            Ok(generation)
        })?
    };

    Ok(ContainerCandidateCustody {
        schema_version: "1.0.0".to_string(),
        workspace_path: canonical_ws.to_string_lossy().to_string(),
        repository_id: expected_git.to_string_lossy().to_string(),
        task_id: task_id.to_string(),
        agent_id: agent.to_string(),
        lease_generation,
        branch: branch.to_string(),
        candidate_sha: candidate_sha.to_string(),
        base_commit: base_commit.to_string(),
    })
}

fn load_and_verify_container_candidate_custody(
    main: &Path,
    checkout: &Path,
    observed: &crate::core::workspace::CheckoutIdentity,
    expected_git: &Path,
    actor: &str,
) -> Result<Option<ContainerCandidateCustody>, error::DecapodError> {
    if !crate::core::workspace::is_in_container_runtime()
        || !crate::core::workspace::is_canonical_decapod_workspace_path(checkout)
    {
        return Ok(None);
    }
    let path = main.join(".git").join(CONTAINER_CANDIDATE_CUSTODY_FILENAME);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }
    let raw = fs::read_to_string(&path).map_err(|_| denied("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let custody: ContainerCandidateCustody =
        serde_json::from_str(&raw).map_err(|_| denied("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let canonical_checkout =
        fs::canonicalize(checkout).map_err(|_| denied("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let expected_repo_id = expected_git.to_string_lossy();
    let observed_head = git_head_commit_oid(&canonical_checkout);
    let observed_base = git_head_commit_oid(main);

    if custody.schema_version != "1.0.0"
        || custody.workspace_path != canonical_checkout.to_string_lossy()
        || custody.repository_id != expected_repo_id
        || custody.agent_id != actor
        || custody.branch != observed.branch
        || observed_head.as_deref() != Some(custody.candidate_sha.as_str())
        || observed_base.as_deref() != Some(custody.base_commit.as_str())
        || !crate::core::workspace::branch_names_task(&observed.branch, &custody.task_id, "")
    {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }
    Ok(Some(custody))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AuthoringBindingInfo {
    pub worktree_id: String,
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: i64,
    pub branch: String,
    pub repository_id: String,
    pub ownership_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_ref: Option<String>,
}

fn worktree_git_dir_suffix(worktree_id: &str) -> Option<&str> {
    if let Some((_, suffix)) = worktree_id.rsplit_once("):/") {
        return Some(&worktree_id[worktree_id.len() - suffix.len() - 1..]);
    }
    if let Some((_, suffix)) = worktree_id.rsplit_once("None:/") {
        return Some(&worktree_id[worktree_id.len() - suffix.len() - 1..]);
    }
    None
}

fn query_container_rebound_binding(
    conn: &Connection,
    observed: &crate::core::workspace::CheckoutIdentity,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    if !crate::core::workspace::is_in_container_runtime()
        || !conn.has_table("authoring_bindings")?
    {
        return Ok(None);
    }
    let Some(observed_git_dir) = worktree_git_dir_suffix(&observed.worktree_id) else {
        return Ok(None);
    };
    let rows: Vec<AuthoringBindingInfo> = match conn.prepare(
        "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id, ownership_kind, external_ref
         FROM authoring_bindings
         WHERE repository_id = ?1 AND branch = ?2",
    ) {
        Ok(mut stmt) => stmt
            .query_map(params![observed.repository_id, observed.branch], |r| {
                Ok(AuthoringBindingInfo {
                    worktree_id: r.get(0)?,
                    task_id: r.get(1)?,
                    agent_id: r.get(2)?,
                    lease_generation: r.get(3)?,
                    branch: r.get(4)?,
                    repository_id: r.get(5)?,
                    ownership_kind: r.get(6)?,
                    external_ref: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?,
        Err(err) if err.to_string().contains("no such column") => {
            let mut stmt = conn.prepare(
                "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id
                 FROM authoring_bindings
                 WHERE repository_id = ?1 AND branch = ?2",
            )?;
            let rows = stmt.query_map(params![observed.repository_id, observed.branch], |r| {
                Ok(AuthoringBindingInfo {
                    worktree_id: r.get(0)?,
                    task_id: r.get(1)?,
                    agent_id: r.get(2)?,
                    lease_generation: r.get(3)?,
                    branch: r.get(4)?,
                    repository_id: r.get(5)?,
                    ownership_kind: OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
                    external_ref: None,
                })
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        }
        Err(err) => return Err(err.into()),
    };
    let mut matching = rows
        .into_iter()
        .filter(|row| worktree_git_dir_suffix(&row.worktree_id) == Some(observed_git_dir));
    let Some(first) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    Ok(Some(first))
}

fn query_binding_by_worktree_id(
    conn: &Connection,
    worktree_id: &str,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    if !conn.has_table("authoring_bindings")? {
        return Ok(None);
    }
    let full = conn
        .query_row(
            "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id, ownership_kind, external_ref
             FROM authoring_bindings
             WHERE worktree_id = ?1",
            [worktree_id],
            |r| {
                Ok(AuthoringBindingInfo {
                    worktree_id: r.get(0)?,
                    task_id: r.get(1)?,
                    agent_id: r.get(2)?,
                    lease_generation: r.get(3)?,
                    branch: r.get(4)?,
                    repository_id: r.get(5)?,
                    ownership_kind: r.get(6)?,
                    external_ref: r.get(7)?,
                })
            },
        )
        .optional();
    match full {
        Ok(binding) => Ok(binding),
        Err(err) if err.to_string().contains("no such column") => Ok(conn
            .query_row(
                "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id
                 FROM authoring_bindings
                 WHERE worktree_id = ?1",
                [worktree_id],
                |r| {
                    Ok(AuthoringBindingInfo {
                        worktree_id: r.get(0)?,
                        task_id: r.get(1)?,
                        agent_id: r.get(2)?,
                        lease_generation: r.get(3)?,
                        branch: r.get(4)?,
                        repository_id: r.get(5)?,
                        ownership_kind: OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
                        external_ref: None,
                    })
                },
            )
            .optional()?),
        Err(err) => Err(err.into()),
    }
}

/// Read-only lookup of any authoring binding recorded for `checkout`.
pub fn lookup_authoring_binding(
    root: &Path,
    checkout: &Path,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Ok(None);
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Ok(None);
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    if !observed.registered || observed.worktree_id.is_empty() {
        return Ok(None);
    }
    if broker.is_state() || crate::core::state_runtime::is_state_project(checkout) {
        return state_lookup_authoring_binding(root, &observed.worktree_id);
    }
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(None);
    }
    let Some(path_str) = db_path.to_str() else {
        return Ok(None);
    };
    let Ok(conn) = crate::core::db::db_connect_for_validate(path_str) else {
        return Ok(None);
    };
    query_binding_by_worktree_id(&conn, &observed.worktree_id)
}

/// True when `checkout` has a recorded `externally_provisioned` binding in `root`.
pub fn is_externally_provisioned_worktree(root: &Path, checkout: &Path) -> bool {
    lookup_authoring_binding(root, checkout)
        .ok()
        .flatten()
        .is_some_and(|binding| binding.ownership_kind == OWNERSHIP_KIND_EXTERNALLY_PROVISIONED)
}

/// Read-only listing of all `externally_provisioned` bindings in `root`.
pub fn list_externally_provisioned_bindings(
    root: &Path,
) -> Result<Vec<AuthoringBindingInfo>, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Ok(vec![]);
    }
    if broker.is_state() {
        let mut out: Vec<AuthoringBindingInfo> = state_list_authoring_bindings(root)?
            .into_iter()
            .filter(|b| b.ownership_kind == OWNERSHIP_KIND_EXTERNALLY_PROVISIONED)
            .collect();
        out.sort_by(|a, b| a.worktree_id.cmp(&b.worktree_id));
        return Ok(out);
    }
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(vec![]);
    }
    let Some(path_str) = db_path.to_str() else {
        return Ok(vec![]);
    };
    let Ok(conn) = crate::core::db::db_connect_for_validate(path_str) else {
        return Ok(vec![]);
    };
    if !conn.has_table("authoring_bindings")? {
        return Ok(vec![]);
    }
    let mut stmt = match conn.prepare(
        "SELECT worktree_id, task_id, agent_id, lease_generation, branch, repository_id, ownership_kind, external_ref
         FROM authoring_bindings
         WHERE ownership_kind = ?1
         ORDER BY worktree_id
         LIMIT 1000",
    ) {
        Ok(stmt) => stmt,
        Err(err) if err.to_string().contains("no such column") => return Ok(vec![]),
        Err(err) => return Err(err.into()),
    };
    let rows = stmt
        .query_map([OWNERSHIP_KIND_EXTERNALLY_PROVISIONED], |r| {
            Ok(AuthoringBindingInfo {
                worktree_id: r.get(0)?,
                task_id: r.get(1)?,
                agent_id: r.get(2)?,
                lease_generation: r.get(3)?,
                branch: r.get(4)?,
                repository_id: r.get(5)?,
                ownership_kind: r.get(6)?,
                external_ref: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Returns `true` when `actor` is missing, whitespace-only, or the `"unknown"` placeholder.
pub(crate) fn is_missing_or_unknown_actor(actor: &str) -> bool {
    let trimmed = actor.trim();
    trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown")
}

#[cfg(test)]
thread_local! {
    static TEST_CURRENT_AGENT_ID: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct TestCurrentAgentIdGuard {
    previous: Option<String>,
}

#[cfg(test)]
impl Drop for TestCurrentAgentIdGuard {
    fn drop(&mut self) {
        TEST_CURRENT_AGENT_ID.with(|cell| {
            *cell.borrow_mut() = self.previous.take();
        });
    }
}

#[cfg(test)]
pub(crate) fn test_current_agent_id_guard(agent_id: &str) -> TestCurrentAgentIdGuard {
    let previous =
        TEST_CURRENT_AGENT_ID.with(|cell| cell.borrow_mut().replace(agent_id.to_string()));
    TestCurrentAgentIdGuard { previous }
}

#[cfg(test)]
pub(crate) fn test_current_agent_id_override() -> Option<String> {
    TEST_CURRENT_AGENT_ID.with(|cell| cell.borrow().clone())
}

/// Canonical fail-closed error when an exclusive claim or authoring action lacks an explicit actor.
pub(crate) fn authoring_actor_required_error() -> error::DecapodError {
    error::DecapodError::ValidationError(
        "AUTHORING_ACTOR_REQUIRED: explicit non-'unknown' actor identity is required; set and export DECAPOD_AGENT_ID=<actor> (or pass --agent <actor>) before claiming a task or provisioning an authoring workspace; inspect current task custody and checkout; do not impersonate another actor or retry an ambiguous write".into(),
    )
}

/// Fail-closed `AUTHORING_ACTOR_REQUIRED` error enriched with recorded worktree/task
/// custody metadata (task ID and recorded lease owner) when available locally (#2761).
pub(crate) fn authoring_actor_required_error_for_checkout(
    store_root: &Path,
    checkout: &Path,
) -> error::DecapodError {
    if let Ok(Some(binding)) = lookup_authoring_binding(store_root, checkout) {
        let task_id = binding.task_id.trim();
        let owner = binding.agent_id.trim();
        if !task_id.is_empty() && !is_missing_or_unknown_actor(owner) {
            return error::DecapodError::ValidationError(format!(
                "AUTHORING_ACTOR_REQUIRED: explicit non-'unknown' actor identity is required; recorded worktree custody is task_id={task_id}, lease_owner={owner} (set and export DECAPOD_AGENT_ID='{owner}' after verifying custody, or pass --agent <actor>); do not impersonate another actor or retry an ambiguous write"
            ));
        }
    }
    authoring_actor_required_error()
}

/// Returns `true` if `task_id` currently holds a checkout binding for any non-`unknown` actor.
pub(crate) fn has_real_actor_checkout_custody(
    conn: &Connection,
    task_id: &str,
) -> Result<bool, error::DecapodError> {
    if !conn.has_table("authoring_bindings")? {
        return Ok(false);
    }
    let mut stmt =
        conn.prepare("SELECT agent_id FROM authoring_bindings WHERE task_id = ?1 LIMIT 65")?;
    let rows = stmt.query_map([task_id], |r| r.get::<_, String>(0))?;
    for row in rows {
        let bound_agent = row?;
        if !is_missing_or_unknown_actor(&bound_agent) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn denied(code: &str) -> error::DecapodError {
    error::DecapodError::ValidationError(format!(
        "{code}: inspect current task custody and checkout; do not impersonate another actor or retry an ambiguous write"
    ))
}

fn denied_with_detail(code: &str, detail: &str) -> error::DecapodError {
    error::DecapodError::ValidationError(format!(
        "{code}: {detail}; inspect current task custody and checkout; do not impersonate another actor or retry an ambiguous write"
    ))
}

#[allow(clippy::too_many_arguments)]
fn emit_authoring_release_on_conn(
    conn: &Connection,
    actor: &str,
    task_id: &str,
    worktree_id: &str,
    branch: &str,
    repository_id: &str,
    lease_generation: i64,
    reason: &str,
    now: &str,
) -> Result<(), error::DecapodError> {
    crate::core::events::append_on_conn(
        conn,
        crate::core::events::WORKSPACE_LIFECYCLE,
        &serde_json::json!({
            "ts": now,
            "event_id": crate::core::ulid::new_ulid(),
            "event_type": "authoring.release",
            "status": "success",
            "actor": actor,
            "task_id": task_id,
            "payload": {
                "worktree_id": worktree_id,
                "branch": branch,
                "repository_id": repository_id,
                "lease_generation": lease_generation,
                "reason": reason,
            }
        }),
    )?;
    Ok(())
}

/// Retire all checkout bindings for `task_id` inside an active task-custody
/// transaction (`yield`, `release`, `reclaim`, `handoff`, `done`, `archive`).
pub(crate) fn retire_task_bindings_on_conn(
    conn: &Connection,
    task_id: &str,
    actor: &str,
    reason: &str,
    now: &str,
) -> Result<usize, error::DecapodError> {
    if !conn.has_table("authoring_bindings")? {
        return Ok(0);
    }
    let mut stmt = conn.prepare(
        "SELECT worktree_id, lease_generation, branch, repository_id
         FROM authoring_bindings
         WHERE task_id = ?1
         ORDER BY worktree_id
         LIMIT 65",
    )?;
    let rows: Vec<(String, i64, String, String)> = stmt
        .query_map([task_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() {
        return Ok(0);
    }
    conn.execute(
        "DELETE FROM authoring_bindings WHERE task_id = ?1",
        [task_id],
    )?;
    let effective_actor = if is_missing_or_unknown_actor(actor) {
        "decapod"
    } else {
        actor
    };
    for (worktree_id, lease_generation, branch, repository_id) in &rows {
        emit_authoring_release_on_conn(
            conn,
            effective_actor,
            task_id,
            worktree_id,
            branch,
            repository_id,
            *lease_generation,
            reason,
            now,
        )?;
    }
    Ok(rows.len())
}

/// Advance an already-admitted checkout binding when the same owner extends
/// the active lease via `todo renew`. Unbound checkouts and transferred leases
/// remain unadmitted until an explicit `workspace ensure`.
pub(crate) fn renew_task_binding_on_conn(
    conn: &Connection,
    task_id: &str,
    actor: &str,
    prev_generation: i64,
    next_generation: i64,
    now: &str,
) -> Result<usize, error::DecapodError> {
    if !conn.has_table("authoring_bindings")? {
        return Ok(0);
    }
    let bound: Option<(String, String, String)> = conn
        .query_row(
            "SELECT worktree_id, branch, repository_id
             FROM authoring_bindings
             WHERE task_id = ?1 AND agent_id = ?2 AND lease_generation = ?3",
            params![task_id, actor, prev_generation],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((worktree_id, branch, repository_id)) = bound else {
        return Ok(0);
    };
    let changed = conn.execute(
        "UPDATE authoring_bindings
         SET lease_generation = ?1, updated_at = ?2
         WHERE worktree_id = ?3 AND task_id = ?4 AND agent_id = ?5 AND lease_generation = ?6",
        params![
            next_generation,
            now,
            worktree_id,
            task_id,
            actor,
            prev_generation
        ],
    )?;
    if changed > 0 {
        crate::core::events::append_on_conn(
            conn,
            crate::core::events::WORKSPACE_LIFECYCLE,
            &serde_json::json!({
                "ts": now,
                "event_id": crate::core::ulid::new_ulid(),
                "event_type": "authoring.renew",
                "status": "success",
                "actor": actor,
                "task_id": task_id,
                "payload": {
                    "worktree_id": worktree_id,
                    "branch": branch,
                    "repository_id": repository_id,
                    "previous_lease_generation": prev_generation,
                    "lease_generation": next_generation,
                }
            }),
        )?;
    }
    Ok(changed)
}

/// Release a checkout binding by `worktree_id` inside a dedicated broker
/// transaction (used by `workspace prune` after worktree removal).
pub fn release_authoring_binding(
    root: &Path,
    worktree_id: &str,
    actor: &str,
    reason: &str,
) -> Result<bool, error::DecapodError> {
    if worktree_id.trim().is_empty() {
        return Ok(false);
    }
    let broker = DbBroker::new(root);
    if broker.is_cloud() || crate::core::cloud_workspace::is_cloud_project(Path::new(worktree_id)) {
        let main_root =
            crate::core::workspace::get_main_repo_root(root).unwrap_or_else(|_| root.to_path_buf());
        if let Ok(store) = crate::core::cloud_workspace::CloudCustodyStore::machine() {
            let _ = store.remove(&main_root, Path::new(worktree_id));
        }
        return Ok(false);
    }
    if broker.is_state() || crate::core::state_runtime::is_state_project(Path::new(worktree_id)) {
        let ws = crate::core::witness_store::HostWitnessStore::open_for_store(root)?;
        return ws.delete(
            crate::core::witness_store::WitnessKind::AuthoringBinding,
            worktree_id,
        );
    }
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(false);
    }
    let effective_actor = if is_missing_or_unknown_actor(actor) {
        "decapod"
    } else {
        actor
    };
    let now = now_iso();
    broker.with_transaction(
        &db_path,
        effective_actor,
        None,
        "workspace.authoring.release",
        |conn| {
            if !conn.has_table("authoring_bindings")? {
                return Ok(false);
            }
            let existing: Option<(String, i64, String, String)> = conn
                .query_row(
                    "SELECT task_id, lease_generation, branch, repository_id
                     FROM authoring_bindings
                     WHERE worktree_id = ?1",
                    [worktree_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((task_id, lease_generation, branch, repository_id)) = existing else {
                return Ok(false);
            };
            conn.execute(
                "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                [worktree_id],
            )?;
            emit_authoring_release_on_conn(
                conn,
                effective_actor,
                &task_id,
                worktree_id,
                &branch,
                &repository_id,
                lease_generation,
                reason,
                &now,
            )?;
            Ok(true)
        },
    )
}

/// Enforce named exclusive shared-resource reservations (`resource:<name>`) at
/// actual shared mutation boundaries without serializing isolated authoring.
pub fn enforce_shared_resource_available(
    root: &Path,
    actor: &str,
    requested_resources: &[&str],
    affected_operation: &str,
) -> Result<(), error::DecapodError> {
    if requested_resources.is_empty() {
        return Ok(());
    }
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return crate::core::cloud_workspace::enforce_cloud_shared_resources(
            root,
            requested_resources,
            affected_operation,
        );
    }
    if broker.is_state() {
        return state_enforce_shared_resource_available(
            root,
            actor,
            requested_resources,
            affected_operation,
        );
    }
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(());
    }
    let now = now_iso();
    let active = crate::core::db::with_local_readonly_bounded(
        &db_path,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        affected_operation,
        "Retry the governed command or inspect `decapod workspace status` once concurrent Local datastore transactions finish.",
        |conn| {
            if !conn.has_table("tasks")? {
                return Ok(Vec::new());
            }
            list_active_exclusive_claims(conn, &now)
        },
    )?;
    let has_verified_actor = !is_missing_or_unknown_actor(actor);
    for requested in requested_resources {
        for claim in &active {
            if claim.agent_id.trim().is_empty()
                || matches!(
                    claim.lease_lifecycle,
                    fleet_coord::LeaseLifecycle::Yielded
                        | fleet_coord::LeaseLifecycle::Released
                        | fleet_coord::LeaseLifecycle::Expired
                )
                || matches!(
                    fleet_coord::lease_state(claim.lease_expires_at.as_deref(), &now),
                    fleet_coord::LeaseState::Expired
                )
            {
                continue;
            }
            if has_verified_actor && claim.agent_id == actor {
                continue;
            }
            if let Some(matched_resource) =
                fleet_coord::matching_resource_reservation(requested, &claim.scope)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "SHARED_RESOURCE_OCCUPIED: operation '{affected_operation}' requires shared resource '{matched_resource}', which is exclusively reserved by active task '{}' (owner '{}', predicate=resource_reservation, affected_operation={affected_operation}). Isolated worktree authoring and local validation remain permitted; wait for custody release or coordinate handoff before mutating '{matched_resource}'.",
                    claim.task_id, claim.agent_id
                )));
            }
        }
    }
    Ok(())
}

/// Explicitly adopt an externally provisioned Git worktree into Decapod
/// authoring custody for an already-claimed task owned by `actor` (#2215).
///
/// External IDs, branch names, and worktree locations never confer governance
/// authority. Admission verifies canonical repository identity, non-main /
/// non-protected checkout status, explicit authenticated actor, active
/// exclusive lease ownership, execution authority, dependency readiness, and
/// the one-task-one-live-worktree invariant.
pub fn admit_external_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
    task_id: &str,
    external_ref: Option<&str>,
) -> Result<AuthoringBindingInfo, error::DecapodError> {
    admit_external_authoring_for_operation(
        root,
        checkout,
        actor,
        task_id,
        external_ref,
        "workspace.attach",
    )
}

pub(crate) fn admit_external_authoring_for_operation(
    root: &Path,
    checkout: &Path,
    actor: &str,
    task_id: &str,
    external_ref: Option<&str>,
    operation: &str,
) -> Result<AuthoringBindingInfo, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Err(denied_with_detail(
            "AUTHORING_PROFILE_UNSUPPORTED",
            "cloud task profiles do not bind host-local external checkouts via local SQLite custody",
        ));
    }
    if broker.is_state() || crate::core::state_runtime::is_state_project(checkout) {
        return state_admit_external_authoring(root, checkout, actor, task_id, external_ref);
    }
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    let task_id = task_id.trim();
    if task_id.is_empty() {
        return Err(denied_with_detail(
            "AUTHORING_TASK_REQUIRED",
            "explicit --task-id is required to attach an externally provisioned workspace",
        ));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let main = crate::core::workspace::get_main_repo_root(checkout)?;
    let expected_store = main.join(".decapod/data");
    let expected_git = fs::canonicalize(main.join(".git")).ok();
    let store_matches = canonical_store_paths_match(root, &expected_store);
    let is_main_checkout = fs::canonicalize(checkout)
        .ok()
        .zip(fs::canonicalize(&main).ok())
        .is_some_and(|(candidate, main_dir)| candidate == main_dir);
    if !observed.registered
        || expected_git
            .as_ref()
            .is_none_or(|git| git.to_string_lossy() != observed.repository_id)
        || is_main_checkout
        || observed.branch.is_empty()
        || crate::core::workspace::is_branch_protected(&observed.branch)
        || !store_matches
    {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "checkout must be a registered non-main Git worktree of this repository on a non-protected branch",
        ));
    }
    // Check delegated authority before the binding becomes visible. The TODO
    // stream also records scope and delegation changes on ancestor tasks.
    let authority_event =
        crate::core::events::latest(root, crate::core::events::TODO)?.map(|event| event.event_id);
    crate::core::effective_grant::enforce_task_operation_if_delegated(
        checkout,
        root,
        operation,
        actor,
        task_id,
        None,
        &[],
    )?;

    let normalized_external_ref = external_ref
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let now = now_iso();

    broker.with_transaction(
        &todo_db_path(root),
        actor,
        None,
        "workspace.authoring.attach",
        |conn| {
            ensure_schema(conn)?;
            if !conn.has_table("tasks")? {
                return Err(denied_with_detail(
                    "AUTHORING_EVIDENCE_UNAVAILABLE",
                    "canonical task custody schema is absent",
                ));
            }
            let task_row: Option<(String, i64, Option<String>, String, String)> = conn
                .query_row(
                    "SELECT assigned_to,COALESCE(lease_generation,0),lease_expires_at,COALESCE(lease_lifecycle,''),status FROM tasks WHERE id=?1",
                    [task_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let Some((owner, generation, expiry, lifecycle, status)) = task_row else {
                return Err(denied_with_detail(
                    "AUTHORING_TASK_NOT_FOUND",
                    &format!("task '{task_id}' does not exist in canonical task custody"),
                ));
            };
            if owner != actor
                || generation <= 0
                || !matches!(status.as_str(), "open" | "in_progress")
                || !LeaseLifecycle::parse(Some(&lifecycle)).holds_exclusive_custody()
                || fleet_coord::lease_state(expiry.as_deref(), &now)
                    != fleet_coord::LeaseState::Active
            {
                return Err(denied("AUTHORING_CUSTODY_STALE"));
            }
            task_journal::check_execution_authority(conn, task_id)?;
            if !load_dependency_readiness(conn, task_id)?.is_ready() {
                return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
            }

            let current_authority_event: Option<String> = conn
                .query_row(
                    "SELECT event_id FROM events WHERE stream = ?1 ORDER BY seq DESC LIMIT 1",
                    [crate::core::events::TODO],
                    |row| row.get(0),
                )
                .optional()?;
            if current_authority_event != authority_event {
                return Err(denied_with_detail(
                    "AUTHORING_AUTHORITY_CHANGED",
                    "task authority changed while attaching the worktree; retry admission",
                ));
            }

            // Retire only durably inactive custody on this checkout or task.
            let now_epoch = parse_epoch_z(&now).unwrap_or(0) as i64;
            let mut inactive_stmt = conn.prepare(
                "SELECT b.worktree_id, b.task_id, b.lease_generation, b.branch, b.repository_id
                 FROM authoring_bindings b
                 LEFT JOIN tasks t ON t.id = b.task_id
                 WHERE (b.worktree_id = ?1 OR b.task_id = ?2)
                   AND (
                       t.id IS NULL
                       OR t.status IN ('done', 'archived')
                       OR t.assigned_to = ''
                       OR t.lease_lifecycle IN ('yielded', 'released', 'expired')
                       OR t.lease_expires_at IS NULL
                       OR t.lease_expires_at = ''
                       OR CAST(rtrim(t.lease_expires_at, 'Z') AS INTEGER) <= ?3
                   )
                 ORDER BY b.worktree_id
                 LIMIT 65",
            )?;
            let inactive_rows: Vec<(String, String, i64, String, String)> = inactive_stmt
                .query_map(params![observed.worktree_id, task_id, now_epoch], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (wt_id, retired_task_id, retired_gen, retired_branch, retired_repo) in inactive_rows
            {
                conn.execute(
                    "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                    [&wt_id],
                )?;
                emit_authoring_release_on_conn(
                    conn,
                    actor,
                    &retired_task_id,
                    &wt_id,
                    &retired_branch,
                    &retired_repo,
                    retired_gen,
                    "inactive_custody_retired",
                    &now,
                )?;
            }

            let prior = query_binding_by_worktree_id(conn, &observed.worktree_id)?;
            if let Some(ref existing) = prior {
                if existing.task_id != task_id {
                    return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
                }
                if existing.branch != observed.branch
                    || existing.repository_id != observed.repository_id
                {
                    return Err(denied_with_detail(
                        "AUTHORING_BINDING_STALE",
                        "worktree identity or branch changed after attachment; detach explicitly before re-attaching",
                    ));
                }
                if existing.agent_id != actor {
                    // Actor holds the current active exclusive lease for task_id;
                    // retire the superseded previous owner's binding on this checkout.
                    conn.execute(
                        "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                        [&observed.worktree_id],
                    )?;
                    emit_authoring_release_on_conn(
                        conn,
                        actor,
                        task_id,
                        &observed.worktree_id,
                        &existing.branch,
                        &existing.repository_id,
                        existing.lease_generation,
                        "superseded_lease_owner",
                        &now,
                    )?;
                }
            }

            let mut replaced_missing_worktree: Option<String> = None;
            let other_task_binding: Option<(String, String, i64, String, String)> = conn
                .query_row(
                    "SELECT worktree_id, agent_id, lease_generation, branch, repository_id
                     FROM authoring_bindings
                     WHERE task_id = ?1 AND worktree_id != ?2",
                    params![task_id, observed.worktree_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            if let Some((other_wt_id, other_agent, other_gen, other_branch, other_repo)) =
                other_task_binding
            {
                if other_agent != actor {
                    conn.execute(
                        "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                        [&other_wt_id],
                    )?;
                    emit_authoring_release_on_conn(
                        conn,
                        actor,
                        task_id,
                        &other_wt_id,
                        &other_branch,
                        &other_repo,
                        other_gen,
                        "superseded_lease_owner",
                        &now,
                    )?;
                } else if crate::core::workspace::is_registered_worktree_id(&main, &other_wt_id) {
                    return Err(denied_with_detail(
                        "AUTHORING_TASK_ALREADY_BOUND",
                        &format!(
                            "task '{task_id}' already holds a live checkout binding on branch '{other_branch}' ({other_wt_id}); one active task lease may bind at most one live worktree"
                        ),
                    ));
                } else {
                    conn.execute(
                        "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                        [&other_wt_id],
                    )?;
                    emit_authoring_release_on_conn(
                        conn,
                        actor,
                        task_id,
                        &other_wt_id,
                        &other_branch,
                        &other_repo,
                        other_gen,
                        "missing_worktree_replaced",
                        &now,
                    )?;
                    replaced_missing_worktree = Some(other_wt_id);
                }
            }

            let reobserved = crate::core::workspace::observe_checkout_checked(checkout)
                .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
            if reobserved != observed {
                return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
            }

            let effective_external_ref = normalized_external_ref.clone().or_else(|| {
                prior
                    .as_ref()
                    .filter(|existing| existing.agent_id == actor)
                    .and_then(|existing| existing.external_ref.clone())
            });
            let result = AuthoringBindingInfo {
                worktree_id: observed.worktree_id.clone(),
                task_id: task_id.to_owned(),
                agent_id: actor.to_owned(),
                lease_generation: generation,
                branch: observed.branch.clone(),
                repository_id: observed.repository_id.clone(),
                ownership_kind: OWNERSHIP_KIND_EXTERNALLY_PROVISIONED.to_string(),
                external_ref: effective_external_ref.clone(),
            };

            let already_identical = prior.as_ref().is_some_and(|existing| existing == &result);
            if !already_identical {
                conn.execute(
                    "INSERT INTO authoring_bindings(
                         worktree_id, task_id, agent_id, lease_generation, branch,
                         repository_id, updated_at, ownership_kind, external_ref
                     )
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(worktree_id) DO UPDATE SET
                         agent_id = excluded.agent_id,
                         lease_generation = excluded.lease_generation,
                         updated_at = excluded.updated_at,
                         ownership_kind = excluded.ownership_kind,
                         external_ref = excluded.external_ref",
                    params![
                        result.worktree_id,
                        result.task_id,
                        result.agent_id,
                        result.lease_generation,
                        result.branch,
                        result.repository_id,
                        now,
                        result.ownership_kind,
                        result.external_ref
                    ],
                )?;
                let mut payload = serde_json::json!({
                    "checkout": observed,
                    "lease_generation": generation,
                    "ownership_kind": OWNERSHIP_KIND_EXTERNALLY_PROVISIONED,
                    "external_ref": effective_external_ref,
                    "previous": prior,
                });
                if let Some(replaced) = replaced_missing_worktree {
                    payload["replaced_missing_worktree"] = serde_json::json!(replaced);
                }
                crate::core::events::append_on_conn(
                    conn,
                    crate::core::events::WORKSPACE_LIFECYCLE,
                    &serde_json::json!({
                        "ts": now,
                        "event_id": crate::core::ulid::new_ulid(),
                        "event_type": "authoring.bind",
                        "status": "success",
                        "actor": actor,
                        "task_id": task_id,
                        "payload": payload,
                    }),
                )?;
            }
            Ok(result)
        },
    )
}

/// Release the authoring custody binding for an externally provisioned worktree
/// without modifying or deleting the externally owned directory, git worktree,
/// branch, or uncommitted files (#2215).
pub fn detach_external_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Err(denied_with_detail(
            "AUTHORING_PROFILE_UNSUPPORTED",
            "cloud task profiles do not manage local external checkout bindings",
        ));
    }
    if broker.is_state() || crate::core::state_runtime::is_state_project(checkout) {
        return state_detach_external_authoring(root, checkout, actor);
    }
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    if !observed.registered || observed.worktree_id.is_empty() {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(None);
    }
    let now = now_iso();
    broker.with_transaction(
        &db_path,
        actor,
        None,
        "workspace.authoring.detach",
        |conn| {
            let Some(existing) = query_binding_by_worktree_id(conn, &observed.worktree_id)? else {
                return Ok(None);
            };
            if existing.ownership_kind != OWNERSHIP_KIND_EXTERNALLY_PROVISIONED {
                return Err(denied_with_detail(
                    "WORKSPACE_DETACH_MANAGED_REFUSED",
                    "workspace detach applies only to externally provisioned workspaces; use `decapod todo release` or `decapod workspace prune` for Decapod-managed workspaces",
                ));
            }
            if existing.agent_id != actor && conn.has_table("tasks")? {
                let task_row: Option<(String, i64, Option<String>, String, String)> = conn
                    .query_row(
                        "SELECT assigned_to,COALESCE(lease_generation,0),lease_expires_at,COALESCE(lease_lifecycle,''),status FROM tasks WHERE id=?1",
                        [&existing.task_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                if let Some((owner, generation, expiry, lifecycle, status)) = task_row {
                    let other_holds_active_custody = owner == existing.agent_id
                        && owner != actor
                        && generation > 0
                        && matches!(status.as_str(), "open" | "in_progress")
                        && LeaseLifecycle::parse(Some(&lifecycle)).holds_exclusive_custody()
                        && fleet_coord::lease_state(expiry.as_deref(), &now)
                            == fleet_coord::LeaseState::Active;
                    if other_holds_active_custody {
                        return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
                    }
                }
            }
            conn.execute(
                "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                [&observed.worktree_id],
            )?;
            emit_authoring_release_on_conn(
                conn,
                actor,
                &existing.task_id,
                &existing.worktree_id,
                &existing.branch,
                &existing.repository_id,
                existing.lease_generation,
                "workspace.detach",
                &now,
            )?;
            Ok(Some(existing))
        },
    )
}

/// Observe the filesystem ourselves; callers cannot supply a verified identity.
/// A successful claim alone never admits authoring. Recheck on each governed use.
pub fn admit_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
) -> Result<(), error::DecapodError> {
    check_authoring(root, checkout, actor, true)
}

pub fn check_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
    bind: bool,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() || crate::core::cloud_workspace::is_cloud_project(checkout) {
        let main_root = crate::core::workspace::get_main_repo_root(checkout)
            .or_else(|_| crate::core::workspace::get_main_repo_root(root))
            .unwrap_or_else(|_| root.to_path_buf());
        return crate::core::cloud_workspace::check_cloud_authoring(
            &main_root, checkout, actor, bind,
        );
    }
    if broker.is_state() || crate::core::state_runtime::is_state_project(checkout) {
        return state_check_authoring(root, checkout, actor, bind);
    }
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let main = crate::core::workspace::get_main_repo_root(checkout)?;
    let expected_store = main.join(".decapod/data");
    // A repository merely placed under the managed directory is not a linked
    // checkout of this repository. Never authorize it from its branch label.
    let expected_git = fs::canonicalize(main.join(".git")).ok();
    let store_matches = fs::canonicalize(root)
        .ok()
        .zip(fs::canonicalize(&expected_store).ok())
        .is_some_and(|(requested, expected)| requested == expected);
    let is_main_checkout = fs::canonicalize(checkout)
        .ok()
        .zip(fs::canonicalize(&main).ok())
        .is_some_and(|(candidate, main_dir)| candidate == main_dir);
    let is_canonical_managed =
        crate::core::workspace::is_canonical_decapod_workspace_path(checkout);
    let repo_matches = expected_git
        .as_ref()
        .is_some_and(|git| git.to_string_lossy() == observed.repository_id);
    let container_custody = if !repo_matches && let Some(ref git) = expected_git {
        load_and_verify_container_candidate_custody(&main, checkout, &observed, git, actor)?
    } else {
        None
    };
    if (!repo_matches && container_custody.is_none())
        || (!observed.registered && container_custody.is_none())
        || observed.branch.is_empty()
        || crate::core::workspace::is_branch_protected(&observed.branch)
        || is_main_checkout
        || !store_matches
    {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }
    let check = |conn: &Connection| -> Result<(), error::DecapodError> {
        let now = now_iso();
        if !conn.has_table("tasks")? {
            return Err(denied_with_detail(
                "AUTHORING_EVIDENCE_UNAVAILABLE",
                "canonical task custody schema is absent",
            ));
        }
        let existing_binding = match query_binding_by_worktree_id(conn, &observed.worktree_id)? {
            Some(binding) => Some(binding),
            None => query_container_rebound_binding(conn, &observed)?,
        };
        let (task_id, ownership_kind, preserved_external_ref) = if let Some(ref custody) =
            container_custody
        {
            (
                custody.task_id.clone(),
                OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
                None,
            )
        } else if let Some(ref binding) = existing_binding
            && binding.ownership_kind == OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
        {
            if binding.repository_id != observed.repository_id || binding.branch != observed.branch
            {
                return Err(denied_with_detail(
                    "AUTHORING_BINDING_STALE",
                    "externally provisioned worktree identity or branch changed after attachment",
                ));
            }
            (
                binding.task_id.clone(),
                OWNERSHIP_KIND_EXTERNALLY_PROVISIONED.to_string(),
                binding.external_ref.clone(),
            )
        } else if is_canonical_managed {
            // Reuse workspace branch resolution: full IDs take precedence over
            // compact ULID prefixes. Ambiguous hashes never acquire custody.
            let mut stmt = conn.prepare("SELECT id,hash FROM tasks ORDER BY id LIMIT 10001")?;
            let rows =
                stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut ids = Vec::new();
            for (count, row) in rows.enumerate() {
                if count >= 10_000 {
                    return Err(denied("AUTHORING_CUSTODY_LIMIT"));
                }
                let (id, hash) = row?;
                if crate::core::workspace::branch_names_task(&observed.branch, &id, &hash) {
                    ids.push(id);
                }
            }
            if ids.len() != 1 {
                return Err(denied("AUTHORING_TASK_AMBIGUOUS"));
            }
            (
                ids.into_iter().next().unwrap(),
                OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
                None,
            )
        } else {
            return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
        };
        let task_id = &task_id;

        let (owner, generation, expiry, lifecycle, status): (
            String,
            i64,
            Option<String>,
            String,
            String,
        ) = conn.query_row(
            "SELECT assigned_to,COALESCE(lease_generation,0),lease_expires_at,COALESCE(lease_lifecycle,''),status FROM tasks WHERE id=?1",
            [task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        if owner != actor
            || generation <= 0
            || !matches!(status.as_str(), "open" | "in_progress")
            || !LeaseLifecycle::parse(Some(&lifecycle)).holds_exclusive_custody()
            || fleet_coord::lease_state(expiry.as_deref(), &now) != fleet_coord::LeaseState::Active
        {
            return Err(denied("AUTHORING_CUSTODY_STALE"));
        }
        task_journal::check_execution_authority(conn, task_id)?;
        if !load_dependency_readiness(conn, task_id)?.is_ready() {
            return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
        }
        if let Some(ref custody) = container_custody {
            if generation != custody.lease_generation {
                return Err(denied("AUTHORING_CUSTODY_STALE"));
            }
            if conn.has_table("authoring_bindings")? {
                let bound_task: Option<(String, i64, String, String)> = conn
                    .query_row(
                        "SELECT agent_id, lease_generation, branch, repository_id FROM authoring_bindings WHERE task_id = ?1 LIMIT 1",
                        [task_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                if let Some((bound_agent, bound_gen, bound_branch, bound_repo)) = bound_task
                    && (bound_agent != actor
                        || bound_gen != generation
                        || bound_branch != observed.branch
                        || bound_repo != custody.repository_id)
                {
                    return Err(denied("AUTHORING_BINDING_STALE"));
                }
            }
            let reobserved = crate::core::workspace::observe_checkout_checked(checkout)
                .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
            if reobserved != observed {
                return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
            }
            return Ok(());
        }
        if !bind && !conn.has_table("authoring_bindings")? {
            return Err(denied("AUTHORING_BINDING_REQUIRED"));
        }

        let mut replaced_missing_worktree: Option<String> = None;
        if bind {
            // Retire only durably inactive custody on this checkout or task.
            // Live bindings survive branch switches, including switches to
            // another task held by the very same actor.
            let now_epoch = parse_epoch_z(&now).unwrap_or(0) as i64;
            let mut inactive_stmt = conn.prepare(
                "SELECT b.worktree_id, b.task_id, b.lease_generation, b.branch, b.repository_id
                 FROM authoring_bindings b
                 LEFT JOIN tasks t ON t.id = b.task_id
                 WHERE (b.worktree_id = ?1 OR b.task_id = ?2)
                   AND (
                       t.id IS NULL
                       OR t.status IN ('done', 'archived')
                       OR t.assigned_to = ''
                       OR t.lease_lifecycle IN ('yielded', 'released', 'expired')
                       OR t.lease_expires_at IS NULL
                       OR t.lease_expires_at = ''
                       OR CAST(rtrim(t.lease_expires_at, 'Z') AS INTEGER) <= ?3
                   )
                 ORDER BY b.worktree_id
                 LIMIT 65",
            )?;
            let inactive_rows: Vec<(String, String, i64, String, String)> = inactive_stmt
                .query_map(params![observed.worktree_id, task_id, now_epoch], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (wt_id, retired_task_id, retired_gen, retired_branch, retired_repo) in inactive_rows
            {
                conn.execute(
                    "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                    [&wt_id],
                )?;
                emit_authoring_release_on_conn(
                    conn,
                    actor,
                    &retired_task_id,
                    &wt_id,
                    &retired_branch,
                    &retired_repo,
                    retired_gen,
                    "inactive_custody_retired",
                    &now,
                )?;
            }
        }

        let mut bound: Option<(String, String, i64, String, String)> = conn
            .query_row(
                "SELECT task_id,agent_id,lease_generation,branch,repository_id FROM authoring_bindings WHERE worktree_id=?1",
                [&observed.worktree_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if bound.is_none()
            && let Some(rebound) = query_container_rebound_binding(conn, &observed)?
        {
            bound = Some((
                rebound.task_id,
                rebound.agent_id,
                rebound.lease_generation,
                rebound.branch,
                rebound.repository_id,
            ));
        }
        let current = (
            task_id.clone(),
            actor.to_owned(),
            generation,
            observed.branch.clone(),
            observed.repository_id.clone(),
        );
        if let Some(ref prior) = bound {
            if prior.0 != *task_id {
                return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
            }
            if prior != &current && !bind {
                return Err(denied("AUTHORING_BINDING_STALE"));
            }
            if prior.3 != current.3 || prior.4 != current.4 {
                return Err(denied("AUTHORING_BINDING_STALE"));
            }
        } else if !bind {
            return Err(denied("AUTHORING_BINDING_REQUIRED"));
        }

        if bind {
            let other_task_binding: Option<(String, String, i64, String, String)> = conn
                .query_row(
                    "SELECT worktree_id, agent_id, lease_generation, branch, repository_id
                     FROM authoring_bindings
                     WHERE task_id = ?1 AND worktree_id != ?2",
                    params![task_id, observed.worktree_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            if let Some((other_wt_id, other_agent, other_gen, other_branch, other_repo)) =
                other_task_binding
            {
                if other_agent != actor {
                    conn.execute(
                        "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                        [&other_wt_id],
                    )?;
                    emit_authoring_release_on_conn(
                        conn,
                        actor,
                        task_id,
                        &other_wt_id,
                        &other_branch,
                        &other_repo,
                        other_gen,
                        "superseded_lease_owner",
                        &now,
                    )?;
                } else if crate::core::workspace::is_registered_worktree_id(&main, &other_wt_id) {
                    return Err(denied_with_detail(
                        "AUTHORING_TASK_ALREADY_BOUND",
                        &format!(
                            "task '{task_id}' already holds a live checkout binding on branch '{other_branch}' ({other_wt_id}); one active task lease may bind at most one live worktree"
                        ),
                    ));
                } else {
                    conn.execute(
                        "DELETE FROM authoring_bindings WHERE worktree_id = ?1",
                        [&other_wt_id],
                    )?;
                    emit_authoring_release_on_conn(
                        conn,
                        actor,
                        task_id,
                        &other_wt_id,
                        &other_branch,
                        &other_repo,
                        other_gen,
                        "missing_worktree_replaced",
                        &now,
                    )?;
                    replaced_missing_worktree = Some(other_wt_id);
                }
            }
        }

        // Detect changes across the transaction as well as across invocations.
        let reobserved = crate::core::workspace::observe_checkout_checked(checkout)
            .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
        if reobserved != observed {
            return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
        }
        if bind && bound.as_ref() != Some(&current) {
            conn.execute(
                "INSERT INTO authoring_bindings(
                     worktree_id,task_id,agent_id,lease_generation,branch,
                     repository_id,updated_at,ownership_kind,external_ref
                 )
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)
                 ON CONFLICT(worktree_id) DO UPDATE SET
                     agent_id=excluded.agent_id,
                     lease_generation=excluded.lease_generation,
                     updated_at=excluded.updated_at,
                     ownership_kind=excluded.ownership_kind,
                     external_ref=excluded.external_ref",
                params![
                    observed.worktree_id,
                    task_id,
                    actor,
                    generation,
                    observed.branch,
                    observed.repository_id,
                    now,
                    ownership_kind,
                    preserved_external_ref
                ],
            )?;
            // Filesystem admission is a workspace lifecycle event, not a
            // mutation of the task projection/journal. Commit with the binding.
            let mut payload = serde_json::json!({
                "checkout": observed,
                "lease_generation": generation,
                "previous": bound,
            });
            if let Some(replaced) = replaced_missing_worktree {
                payload["replaced_missing_worktree"] = serde_json::json!(replaced);
            }
            crate::core::events::append_on_conn(
                conn,
                crate::core::events::WORKSPACE_LIFECYCLE,
                &serde_json::json!({
                    "ts": now,
                    "event_id": crate::core::ulid::new_ulid(),
                    "event_type": "authoring.bind",
                    "status": "success",
                    "actor": actor,
                    "task_id": task_id,
                    "payload": payload,
                }),
            )?;
        }
        Ok(())
    };
    if bind {
        broker.with_transaction(
            &todo_db_path(root),
            actor,
            None,
            "workspace.authoring.bind",
            |conn| {
                ensure_schema(conn)?;
                check(conn)
            },
        )
    } else {
        let db_path = todo_db_path(root);
        if !db_path.exists() {
            return Err(denied_with_detail(
                "AUTHORING_EVIDENCE_UNAVAILABLE",
                "canonical task datastore is absent",
            ));
        }
        let path_str = db_path
            .to_str()
            .ok_or_else(|| denied("AUTHORING_STORE_INVALID"))?;
        let timeout = std::time::Duration::from_secs(2);
        let started = std::time::Instant::now();
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            let attempt_timeout = remaining.min(std::time::Duration::from_millis(250));
            let result = crate::core::db::db_connect_readonly_bounded(path_str, attempt_timeout)
                .map_err(|err| {
                    if err.storage_failure_kind().is_contention() {
                        err
                    } else {
                        denied_with_detail(
                            "AUTHORING_EVIDENCE_UNAVAILABLE",
                            "canonical task datastore could not be opened for verification",
                        )
                    }
                })
                .and_then(|conn| {
                    crate::core::storage_compaction::check_read_compatibility(&conn)?;
                    check(&conn)
                });
            match result {
                Err(err) if err.storage_failure_kind().is_contention() => {
                    let remaining = timeout.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        return Err(denied_with_detail(
                            "AUTHORING_READ_CONTENTION",
                            "checkout custody could not be verified within 2000ms. No governed operation was admitted. Retry the same workspace status or checkpoint when the Local datastore becomes available",
                        ));
                    }
                    std::thread::sleep(remaining.min(std::time::Duration::from_millis(25)));
                }
                result => return result,
            }
        }
    }
}

// ============================================================================
// Plane 4 Host-Local Authoring Custody for `[repo] backend = "state"`
// ============================================================================

fn canonical_store_paths_match(requested: &Path, expected: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (fs::canonicalize(requested), fs::canonicalize(expected)) {
        return a == b;
    }
    let norm = |p: &Path| -> PathBuf {
        if let Ok(c) = fs::canonicalize(p) {
            return c;
        }
        if let (Some(parent), Some(name)) = (p.parent(), p.file_name()) {
            if let Ok(cp) = fs::canonicalize(parent) {
                return cp.join(name);
            }
            if let (Some(gp), Some(pname)) = (parent.parent(), parent.file_name())
                && let Ok(cgp) = fs::canonicalize(gp)
            {
                return cgp.join(pname).join(name);
            }
        }
        p.to_path_buf()
    };
    norm(requested) == norm(expected)
}

fn state_lookup_authoring_binding(
    root: &Path,
    worktree_id: &str,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    use crate::core::witness_store::{HostWitnessStore, WitnessKind, WitnessStore};
    let witness_db = crate::core::state_runtime::witness_db_path_for_store(root);
    if !witness_db.exists() {
        return Ok(None);
    }
    let ws = HostWitnessStore::open_for_store(root)?;
    let Some(rec) = ws.get(WitnessKind::AuthoringBinding, worktree_id)? else {
        return Ok(None);
    };
    let binding: AuthoringBindingInfo = serde_json::from_str(&rec.envelope_json).map_err(|e| {
        error::DecapodError::ValidationError(format!("corrupt state authoring binding: {e}"))
    })?;
    Ok(Some(binding))
}

fn state_list_authoring_bindings(
    root: &Path,
) -> Result<Vec<AuthoringBindingInfo>, error::DecapodError> {
    use crate::core::witness_store::{HostWitnessStore, WitnessKind, WitnessStore};
    let witness_db = crate::core::state_runtime::witness_db_path_for_store(root);
    if !witness_db.exists() {
        return Ok(Vec::new());
    }
    let ws = HostWitnessStore::open_for_store(root)?;
    let mut out = Vec::new();
    for rec in ws.list(Some(WitnessKind::AuthoringBinding))? {
        if let Ok(binding) = serde_json::from_str::<AuthoringBindingInfo>(&rec.envelope_json) {
            out.push(binding);
        }
    }
    Ok(out)
}

fn state_upsert_authoring_binding(
    root: &Path,
    binding: &AuthoringBindingInfo,
) -> Result<(), error::DecapodError> {
    use crate::core::witness_store::{HostWitnessStore, WitnessKind, WitnessRecord, WitnessStore};
    use sha2::{Digest, Sha256};
    let ws = HostWitnessStore::open_for_store(root)?;
    let envelope_json = serde_json::to_string(binding)
        .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?;
    let payload_hash = format!("sha256:{:x}", Sha256::digest(envelope_json.as_bytes()));
    let rec = WitnessRecord {
        kind: WitnessKind::AuthoringBinding,
        key: binding.worktree_id.clone(),
        payload_hash,
        status: "active".to_string(),
        commit_marker: format!("gen:{}", binding.lease_generation),
        envelope_json,
        created_at: now_iso(),
    };
    ws.upsert(&rec)
}

pub(crate) fn retire_state_task_bindings(
    root: &Path,
    task_id: &str,
) -> Result<usize, error::DecapodError> {
    use crate::core::witness_store::{HostWitnessStore, WitnessKind};
    let bindings = state_list_authoring_bindings(root)?;
    let mut removed = 0usize;
    if bindings.is_empty() {
        return Ok(0);
    }
    let ws = HostWitnessStore::open_for_store(root)?;
    for binding in bindings {
        if binding.task_id == task_id
            && ws.delete(WitnessKind::AuthoringBinding, &binding.worktree_id)?
        {
            removed += 1;
        }
    }
    Ok(removed)
}

pub(crate) fn renew_state_task_binding(
    root: &Path,
    task_id: &str,
    actor: &str,
    prev_generation: u64,
    next_generation: u64,
) -> Result<usize, error::DecapodError> {
    let bindings = state_list_authoring_bindings(root)?;
    let mut updated = 0usize;
    for mut binding in bindings {
        if binding.task_id == task_id
            && binding.agent_id == actor
            && binding.lease_generation == prev_generation as i64
        {
            binding.lease_generation = next_generation as i64;
            state_upsert_authoring_binding(root, &binding)?;
            updated += 1;
        }
    }
    Ok(updated)
}

fn state_retire_inactive_bindings(
    root: &Path,
    sidecar: &crate::core::sidecar_state::SidecarStateRepo,
    worktree_id: &str,
    task_id: &str,
    now_secs: u64,
) -> Result<(), error::DecapodError> {
    use crate::core::state_backend::FrontierTodoStore;
    use crate::core::witness_store::{HostWitnessStore, WitnessKind};
    let bindings = state_list_authoring_bindings(root)?;
    if bindings.is_empty() {
        return Ok(());
    }
    let ws = HostWitnessStore::open_for_store(root)?;
    for binding in bindings {
        if binding.worktree_id != worktree_id && binding.task_id != task_id {
            continue;
        }
        let active_ok = sidecar.get_task(&binding.task_id)?.is_some_and(|t| {
            matches!(t.status.as_str(), "open" | "in_progress")
                && t.assigned_to.as_deref().is_some_and(|a| !a.is_empty())
                && t.lease_expires_at.is_some_and(|exp| exp > now_secs)
        });
        if !active_ok {
            let _ = ws.delete(WitnessKind::AuthoringBinding, &binding.worktree_id)?;
        }
    }
    Ok(())
}

fn state_enforce_shared_resource_available(
    root: &Path,
    actor: &str,
    requested_resources: &[&str],
    affected_operation: &str,
) -> Result<(), error::DecapodError> {
    use crate::core::state_backend::FrontierTodoStore;
    let sidecar = crate::core::state_runtime::open_sidecar_for_store(root)?;
    let now_secs = now_unix_secs();
    let has_verified_actor = !is_missing_or_unknown_actor(actor);

    for lock in sidecar.list_resource_locks()? {
        if lock.lease_expires_at <= now_secs {
            continue;
        }
        if has_verified_actor && lock.agent_id == actor {
            continue;
        }
        for requested in requested_resources {
            if let Some(matched) =
                fleet_coord::matching_resource_reservation(requested, &lock.resource_key)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "SHARED_RESOURCE_OCCUPIED: operation '{affected_operation}' requires shared resource '{matched}', which is exclusively reserved by active task '{}' (owner '{}', predicate=resource_reservation, affected_operation={affected_operation}).",
                    lock.task_id, lock.agent_id
                )));
            }
        }
    }

    for task in sidecar.list_active()? {
        let Some(ref owner) = task.assigned_to else {
            continue;
        };
        if owner.trim().is_empty() || task.lease_expires_at.is_none_or(|exp| exp <= now_secs) {
            continue;
        }
        if has_verified_actor && owner == actor {
            continue;
        }
        for requested in requested_resources {
            if let Some(matched) =
                fleet_coord::matching_resource_reservation(requested, &task.scope)
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "SHARED_RESOURCE_OCCUPIED: operation '{affected_operation}' requires shared resource '{matched}', which is exclusively reserved by active task '{}' (owner '{}', predicate=resource_reservation, affected_operation={affected_operation}).",
                    task.id, owner
                )));
            }
        }
    }
    Ok(())
}

fn state_admit_external_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
    task_id: &str,
    external_ref: Option<&str>,
) -> Result<AuthoringBindingInfo, error::DecapodError> {
    use crate::core::state_backend::FrontierTodoStore;
    use crate::core::witness_store::{HostWitnessStore, WitnessKind};
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    let task_id = task_id.trim();
    if task_id.is_empty() {
        return Err(denied_with_detail(
            "AUTHORING_TASK_REQUIRED",
            "explicit --task-id is required to attach an externally provisioned workspace",
        ));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let main = crate::core::workspace::get_main_repo_root(checkout)?;
    let expected_store = main.join(".decapod/data");
    let expected_git = fs::canonicalize(main.join(".git")).ok();
    let store_matches = canonical_store_paths_match(root, &expected_store);
    let is_main_checkout = fs::canonicalize(checkout)
        .ok()
        .zip(fs::canonicalize(&main).ok())
        .is_some_and(|(candidate, main_dir)| candidate == main_dir);
    if !observed.registered
        || expected_git
            .as_ref()
            .is_none_or(|git| git.to_string_lossy() != observed.repository_id)
        || is_main_checkout
        || observed.branch.is_empty()
        || crate::core::workspace::is_branch_protected(&observed.branch)
        || !store_matches
    {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "checkout must be a registered non-main Git worktree of this repository on a non-protected branch",
        ));
    }

    let sidecar = crate::core::state_runtime::open_sidecar_for_store(root)?;
    let now_secs = now_unix_secs();
    let Some(task) = sidecar.get_task(task_id)? else {
        return Err(denied_with_detail(
            "AUTHORING_TASK_NOT_FOUND",
            &format!("task '{task_id}' does not exist in sidecar task custody"),
        ));
    };
    let generation = task.lease_generation as i64;
    if task.assigned_to.as_deref() != Some(actor)
        || generation <= 0
        || !matches!(task.status.as_str(), "open" | "in_progress")
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
    {
        return Err(denied("AUTHORING_CUSTODY_STALE"));
    }
    if !super::todo_state::dependency_readiness_state(&sidecar, task_id)?.is_ready() {
        return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
    }

    state_retire_inactive_bindings(root, &sidecar, &observed.worktree_id, task_id, now_secs)?;

    let prior = state_lookup_authoring_binding(root, &observed.worktree_id)?;
    let ws = HostWitnessStore::open_for_store(root)?;
    if let Some(ref existing) = prior {
        if existing.task_id != task_id {
            return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
        }
        if existing.branch != observed.branch || existing.repository_id != observed.repository_id {
            return Err(denied_with_detail(
                "AUTHORING_BINDING_STALE",
                "worktree identity or branch changed after attachment; detach explicitly before re-attaching",
            ));
        }
        if existing.agent_id != actor {
            let _ = ws.delete(WitnessKind::AuthoringBinding, &observed.worktree_id)?;
        }
    }

    for other in state_list_authoring_bindings(root)? {
        if other.task_id == task_id && other.worktree_id != observed.worktree_id {
            if other.agent_id != actor {
                let _ = ws.delete(WitnessKind::AuthoringBinding, &other.worktree_id)?;
            } else if crate::core::workspace::is_registered_worktree_id(&main, &other.worktree_id) {
                return Err(denied_with_detail(
                    "AUTHORING_TASK_ALREADY_BOUND",
                    &format!(
                        "task '{task_id}' already holds a live checkout binding on branch '{}' ({}); one active task lease may bind at most one live worktree",
                        other.branch, other.worktree_id
                    ),
                ));
            } else {
                let _ = ws.delete(WitnessKind::AuthoringBinding, &other.worktree_id)?;
            }
        }
    }

    let reobserved = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    if reobserved != observed {
        return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
    }

    let normalized_external_ref = external_ref
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            prior
                .as_ref()
                .filter(|existing| existing.agent_id == actor)
                .and_then(|existing| existing.external_ref.clone())
        });
    let result = AuthoringBindingInfo {
        worktree_id: observed.worktree_id.clone(),
        task_id: task_id.to_owned(),
        agent_id: actor.to_owned(),
        lease_generation: generation,
        branch: observed.branch.clone(),
        repository_id: observed.repository_id.clone(),
        ownership_kind: OWNERSHIP_KIND_EXTERNALLY_PROVISIONED.to_string(),
        external_ref: normalized_external_ref,
    };
    state_upsert_authoring_binding(root, &result)?;
    Ok(result)
}

fn state_detach_external_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
) -> Result<Option<AuthoringBindingInfo>, error::DecapodError> {
    use crate::core::state_backend::FrontierTodoStore;
    use crate::core::witness_store::{HostWitnessStore, WitnessKind};
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    if !observed.registered || observed.worktree_id.is_empty() {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }
    let Some(existing) = state_lookup_authoring_binding(root, &observed.worktree_id)? else {
        return Ok(None);
    };
    if existing.ownership_kind != OWNERSHIP_KIND_EXTERNALLY_PROVISIONED {
        return Err(denied_with_detail(
            "WORKSPACE_DETACH_MANAGED_REFUSED",
            "workspace detach applies only to externally provisioned workspaces; use `decapod todo release` or `decapod workspace prune` for Decapod-managed workspaces",
        ));
    }
    if existing.agent_id != actor {
        let sidecar = crate::core::state_runtime::open_sidecar_for_store(root)?;
        let now_secs = now_unix_secs();
        if let Some(task) = sidecar.get_task(&existing.task_id)? {
            let other_active = task.assigned_to.as_deref() == Some(existing.agent_id.as_str())
                && task.lease_generation > 0
                && matches!(task.status.as_str(), "open" | "in_progress")
                && task.lease_expires_at.is_some_and(|exp| exp > now_secs);
            if other_active {
                return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
            }
        }
    }
    let ws = HostWitnessStore::open_for_store(root)?;
    let _ = ws.delete(WitnessKind::AuthoringBinding, &observed.worktree_id)?;
    Ok(Some(existing))
}

fn state_check_authoring(
    root: &Path,
    checkout: &Path,
    actor: &str,
    bind: bool,
) -> Result<(), error::DecapodError> {
    use crate::core::state_backend::FrontierTodoStore;
    use crate::core::witness_store::{HostWitnessStore, WitnessKind};
    if is_missing_or_unknown_actor(actor) {
        return Err(authoring_actor_required_error_for_checkout(root, checkout));
    }
    if crate::core::workspace::has_symlink_alias(checkout) {
        return Err(denied_with_detail(
            "AUTHORING_CHECKOUT_UNVERIFIED",
            "symlink-aliased checkout path is refused",
        ));
    }
    let observed = crate::core::workspace::observe_checkout_checked(checkout)
        .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
    let main = crate::core::workspace::get_main_repo_root(checkout)?;
    let expected_store = main.join(".decapod/data");
    let expected_git = fs::canonicalize(main.join(".git")).ok();
    let store_matches = canonical_store_paths_match(root, &expected_store);
    let is_main_checkout = fs::canonicalize(checkout)
        .ok()
        .zip(fs::canonicalize(&main).ok())
        .is_some_and(|(candidate, main_dir)| candidate == main_dir);
    let is_canonical_managed =
        crate::core::workspace::is_canonical_decapod_workspace_path(checkout);
    let repo_matches = expected_git
        .as_ref()
        .is_some_and(|git| git.to_string_lossy() == observed.repository_id);
    let container_custody = if !repo_matches && let Some(ref git) = expected_git {
        load_and_verify_container_candidate_custody(&main, checkout, &observed, git, actor)?
    } else {
        None
    };
    if (!repo_matches && container_custody.is_none())
        || (!observed.registered && container_custody.is_none())
        || observed.branch.is_empty()
        || crate::core::workspace::is_branch_protected(&observed.branch)
        || is_main_checkout
        || !store_matches
    {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    }

    let sidecar = crate::core::state_runtime::open_sidecar_for_store(root)?;
    let now_secs = now_unix_secs();
    let existing_binding = state_lookup_authoring_binding(root, &observed.worktree_id)?;

    let (task_id, ownership_kind, preserved_external_ref) = if let Some(ref custody) =
        container_custody
    {
        (
            custody.task_id.clone(),
            OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
            None,
        )
    } else if let Some(ref binding) = existing_binding
        && binding.ownership_kind == OWNERSHIP_KIND_EXTERNALLY_PROVISIONED
    {
        if binding.repository_id != observed.repository_id || binding.branch != observed.branch {
            return Err(denied_with_detail(
                "AUTHORING_BINDING_STALE",
                "externally provisioned worktree identity or branch changed after attachment",
            ));
        }
        (
            binding.task_id.clone(),
            OWNERSHIP_KIND_EXTERNALLY_PROVISIONED.to_string(),
            binding.external_ref.clone(),
        )
    } else if is_canonical_managed {
        let active = sidecar.list_active()?;
        let mut ids = Vec::new();
        for t in active {
            let hash = if t.hash.is_empty() {
                super::task_hash_from_id(&t.id)
            } else {
                t.hash.clone()
            };
            if crate::core::workspace::branch_names_task(&observed.branch, &t.id, &hash) {
                ids.push(t.id);
            }
        }
        if ids.len() != 1 {
            return Err(denied("AUTHORING_TASK_AMBIGUOUS"));
        }
        (
            ids.into_iter().next().unwrap(),
            OWNERSHIP_KIND_DECAPOD_MANAGED.to_string(),
            None,
        )
    } else {
        return Err(denied("AUTHORING_CHECKOUT_UNVERIFIED"));
    };

    let Some(task) = sidecar.get_task(&task_id)? else {
        return Err(denied("AUTHORING_CUSTODY_STALE"));
    };
    let generation = task.lease_generation as i64;
    if task.assigned_to.as_deref() != Some(actor)
        || generation <= 0
        || !matches!(task.status.as_str(), "open" | "in_progress")
        || task.lease_expires_at.is_none_or(|exp| exp <= now_secs)
    {
        return Err(denied("AUTHORING_CUSTODY_STALE"));
    }
    if !super::todo_state::dependency_readiness_state(&sidecar, &task_id)?.is_ready() {
        return Err(denied("AUTHORING_DEPENDENCIES_BLOCKED"));
    }
    if let Some(ref custody) = container_custody {
        if generation != custody.lease_generation {
            return Err(denied("AUTHORING_CUSTODY_STALE"));
        }
        for other in state_list_authoring_bindings(root)? {
            if other.task_id == task_id
                && (other.agent_id != actor
                    || other.lease_generation != generation
                    || other.branch != observed.branch
                    || other.repository_id != custody.repository_id)
            {
                return Err(denied("AUTHORING_BINDING_STALE"));
            }
        }
        let reobserved = crate::core::workspace::observe_checkout_checked(checkout)
            .map_err(|timeout| timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"))?;
        if reobserved != observed {
            return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
        }
        return Ok(());
    }

    if bind {
        state_retire_inactive_bindings(root, &sidecar, &observed.worktree_id, &task_id, now_secs)?;
    }

    let bound = state_lookup_authoring_binding(root, &observed.worktree_id)?;
    let desired = AuthoringBindingInfo {
        worktree_id: observed.worktree_id.clone(),
        task_id: task_id.clone(),
        agent_id: actor.to_owned(),
        lease_generation: generation,
        branch: observed.branch.clone(),
        repository_id: observed.repository_id.clone(),
        ownership_kind,
        external_ref: preserved_external_ref,
    };

    if let Some(ref prior) = bound {
        if prior.task_id != task_id {
            return Err(denied("AUTHORING_CHECKOUT_OCCUPIED"));
        }
        if prior.branch != desired.branch || prior.repository_id != desired.repository_id {
            return Err(denied("AUTHORING_BINDING_STALE"));
        }
        if !bind
            && (prior.agent_id != desired.agent_id
                || prior.lease_generation != desired.lease_generation)
        {
            return Err(denied("AUTHORING_BINDING_STALE"));
        }
    } else if !bind {
        return Err(denied("AUTHORING_BINDING_REQUIRED"));
    }

    if bind {
        use fs2::FileExt;
        use sha2::{Digest, Sha256};
        let canon_main = fs::canonicalize(&main).unwrap_or_else(|_| main.clone());
        let repo_hash = format!(
            "{:x}",
            Sha256::digest(canon_main.as_os_str().as_encoded_bytes())
        );
        let lock_dir = std::env::temp_dir().join("decapod-locks");
        crate::core::fs_permissions::ensure_private_dir(&lock_dir)
            .map_err(error::DecapodError::IoError)?;
        let bind_lock_file = crate::core::fs_permissions::open_private_file(
            &lock_dir.join(format!("authoring-bind-{}.lock", &repo_hash[..24])),
            fs::OpenOptions::new().read(true).write(true).create(true),
        )?;
        bind_lock_file
            .lock_exclusive()
            .map_err(error::DecapodError::IoError)?;
        let ws = HostWitnessStore::open_for_store(root)?;
        for other in state_list_authoring_bindings(root)? {
            if other.task_id == task_id && other.worktree_id != observed.worktree_id {
                if other.agent_id != actor {
                    let _ = ws.delete(WitnessKind::AuthoringBinding, &other.worktree_id)?;
                } else if crate::core::workspace::is_registered_worktree_id(
                    &main,
                    &other.worktree_id,
                ) {
                    let _ = bind_lock_file.unlock();
                    return Err(denied_with_detail(
                        "AUTHORING_TASK_ALREADY_BOUND",
                        &format!(
                            "task '{task_id}' already holds a live checkout binding on branch '{}' ({}); one active task lease may bind at most one live worktree",
                            other.branch, other.worktree_id
                        ),
                    ));
                } else {
                    let _ = ws.delete(WitnessKind::AuthoringBinding, &other.worktree_id)?;
                }
            }
        }
        let reobserved = match crate::core::workspace::observe_checkout_checked(checkout) {
            Ok(reobserved) => reobserved,
            Err(timeout) => {
                let _ = bind_lock_file.unlock();
                return Err(timeout.to_decapod_error("AUTHORING_CHECKOUT_UNVERIFIED"));
            }
        };
        if reobserved != observed {
            let _ = bind_lock_file.unlock();
            return Err(denied("AUTHORING_CHECKOUT_CHANGED"));
        }
        if bound.as_ref() != Some(&desired) {
            state_upsert_authoring_binding(root, &desired)?;
        }
        let _ = bind_lock_file.unlock();
    }
    Ok(())
}

#[cfg(test)]
mod container_rebinding_tests {
    use super::*;

    #[test]
    fn worktree_git_dir_suffix_extracts_canonical_git_dir_for_some_and_none_btime() {
        assert_eq!(
            worktree_git_dir_suffix(
                "16777234:99123:Some(SystemTime { tv_sec: 1700000000, tv_nsec: 42 }):/Users/arx/src/decapod/.git/worktrees/wt1"
            ),
            Some("/Users/arx/src/decapod/.git/worktrees/wt1")
        );
        assert_eq!(
            worktree_git_dir_suffix("42:99123:None:/Users/arx/src/decapod/.git/worktrees/wt1"),
            Some("/Users/arx/src/decapod/.git/worktrees/wt1")
        );
        assert_eq!(worktree_git_dir_suffix("invalid-id"), None);
    }

    #[test]
    fn query_container_rebound_binding_matches_host_binding_across_vm_device_change() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let conn = Connection::open(tmp.path().join("authoring.db")).expect("sqlite db");
        conn.execute_batch(
            "CREATE TABLE authoring_bindings (
                worktree_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                lease_generation INTEGER NOT NULL,
                branch TEXT NOT NULL,
                repository_id TEXT NOT NULL,
                ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed',
                external_ref TEXT
            );",
        )
        .expect("create authoring_bindings");
        conn.execute(
            "INSERT INTO authoring_bindings (worktree_id, task_id, agent_id, lease_generation, branch, repository_id, ownership_kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                "16777234:111:Some(SystemTime { tv_sec: 1700000000, tv_nsec: 0 }):/repo/.git/worktrees/wt-a",
                "bugs_01test",
                "agent-a",
                1i64,
                "agent/agent-a/bugs_01test-fix",
                "/repo/.git",
                OWNERSHIP_KIND_DECAPOD_MANAGED
            ],
        )
        .expect("insert host binding");

        let container_observed = crate::core::workspace::CheckoutIdentity {
            repository_id: "/repo/.git".to_string(),
            worktree_id: "42:111:None:/repo/.git/worktrees/wt-a".to_string(),
            branch: "agent/agent-a/bugs_01test-fix".to_string(),
            registered: true,
        };
        let wrong_git_dir = crate::core::workspace::CheckoutIdentity {
            repository_id: "/repo/.git".to_string(),
            worktree_id: "42:111:None:/repo/.git/worktrees/wt-b".to_string(),
            branch: "agent/agent-a/bugs_01test-fix".to_string(),
            registered: true,
        };

        // Temporarily simulate container runtime via DECAPOD_CONTAINER=1
        let prev = std::env::var_os("DECAPOD_CONTAINER");
        unsafe {
            std::env::set_var("DECAPOD_CONTAINER", "1");
        }
        let matched = query_container_rebound_binding(&conn, &container_observed).expect("query");
        let unmatched = query_container_rebound_binding(&conn, &wrong_git_dir).expect("query");
        unsafe {
            match prev {
                Some(val) => std::env::set_var("DECAPOD_CONTAINER", val),
                None => std::env::remove_var("DECAPOD_CONTAINER"),
            }
        }

        let matched = matched.expect("should match host binding across VM device change");
        assert_eq!(matched.task_id, "bugs_01test");
        assert_eq!(matched.agent_id, "agent-a");
        assert!(
            unmatched.is_none(),
            "different worktree git_dir must never match"
        );
    }
}
