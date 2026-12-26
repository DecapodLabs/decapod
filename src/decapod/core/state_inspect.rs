//! Read-only project inspection. Avoid normal startup, session acquisition,
//! witness databases, lazy initialization and automatic sidecar fetches.
use super::{
    observability_projections::snapshot::{
        RemoteReadDiagnosticKind, read_tasks_readonly_for_backend,
    },
    sidecar_state::{
        ActiveFrontierState, REF_FRONTIER_ACTIVE, REF_MANIFEST, SIDECAR_SCHEMA_VERSION,
        SidecarStateRepo,
    },
    state_backend::{AuthorityPlane, LeaseAuthority, StateBackendKind},
    state_migrate, state_runtime,
};
use crate::cli::DecapodProjectConfig;
use memoria_core::git_transport::{GitBatchReader, resolve_ref_opt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

const MAX_TASKS: usize = 500;
const MAX_ARCHIVE: usize = 10_000;
const MAX_CLOUD: usize = 1024;
const RECEIPTS: &str = "refs/decapod/governance/tasks";

pub(crate) fn inspect(root: &Path, offset: usize, limit: usize, allow_cloud: bool) -> Value {
    let mut result = json!({
        "schema_version":"decapod.state-inspection.v1", "read_only":true,
        "project_root":root, "offset":offset, "tasks":[], "complete":false,
        "status":"unavailable", "implicit_fallback_occurred":false
    });
    match read(root, offset, limit, allow_cloud) {
        Ok(page) => {
            result["status"] = json!("ready");
            result["backend"] = json!(page.backend);
            result["revision"] = json!(page.revision);
            result["total"] = json!(page.total);
            result["complete"] = json!(page.complete);
            result["tasks"] = Value::Array(page.tasks);
        }
        Err(status) => result["status"] = json!(status),
    }
    result
}

struct Page {
    backend: &'static str,
    revision: String,
    total: usize,
    complete: bool,
    tasks: Vec<Value>,
}

type Observation<T> = Result<T, &'static str>;

fn read(root: &Path, offset: usize, limit: usize, allow_cloud: bool) -> Observation<Page> {
    let cfg_path = root.join(".decapod/config.toml");
    if !(1..=MAX_TASKS).contains(&limit) {
        return Err("unsupported");
    }
    if !root.join(".git").exists() || !cfg_path.is_file() {
        return Err("missing");
    }
    if cfg_path.canonicalize().map_err(|_| "denied")? != cfg_path {
        return Err("denied");
    }
    let before = std::fs::read(&cfg_path).map_err(|_| "denied")?;
    let config = DecapodProjectConfig::load(root).map_err(|_| "unsupported")?;
    let backend = state_runtime::effective_backend_for_project(root);
    let page = if backend.is_cloud() {
        if !allow_cloud {
            return Err("offline");
        }
        cloud(root, offset, limit)?
    } else {
        if backend.is_sqlite()
            || config
                .state
                .backend
                .is_some_and(|kind| kind != StateBackendKind::Sidecar)
        {
            return Err("unsupported");
        }
        if config.state.local_path.is_some() || config.state.suffix != ".decapod" {
            return Err("denied");
        }
        let target = state_migrate::resolve_project_state_target(root, &config.state)
            .map_err(|_| "denied")?;
        for repo in [root, target.project_root.as_path()] {
            if state_migrate::is_migration_in_progress(&repo.join(".decapod/data")) {
                return Err("stale");
            }
        }
        local(&target, offset, limit)?
    };
    if std::fs::read(&cfg_path).map_err(|_| "stale")? != before
        || state_runtime::effective_backend_for_project(root) != backend
    {
        return Err("stale");
    }
    Ok(page)
}

fn cloud(root: &Path, offset: usize, limit: usize) -> Observation<Page> {
    let identity = super::repo_identity::resolve_repository_identity(root).map_err(|_| "denied")?;
    let outcome = read_tasks_readonly_for_backend(root, root, true, MAX_CLOUD);
    if let Some(diag) = outcome.diagnostic {
        return Err(if diag.kind == RemoteReadDiagnosticKind::ScopeMismatch {
            "denied"
        } else {
            "unavailable"
        });
    }
    if outcome.source != "remote_dactyl"
        || outcome.implicit_fallback_occurred
        || super::repo_identity::resolve_repository_identity(root).map_err(|_| "denied")?
            != identity
    {
        return Err("denied");
    }
    let total = outcome.tasks.len();
    let rows: Vec<_> = outcome.tasks.into_iter().map(|t| json!({
        "id":t.id,"title":t.title,"status":t.status,"priority":t.priority,
        "assigned_to":t.assigned_to,"revision":t.revision,"lease_generation":t.lease_generation,
        "depends_on":t.depends_on,"blocks":t.blocks,"updated_at":t.updated_at
    })).collect();
    let revision = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(&identity.canonical_name, &rows)).map_err(|_| "unavailable")?
        )
    );
    Ok(Page {
        backend: "cloud",
        revision,
        total,
        complete: total < MAX_CLOUD,
        tasks: rows.into_iter().skip(offset).take(limit).collect(),
    })
}

fn anchors(dir: &Path) -> Observation<(String, String, Option<String>)> {
    let get = |name| resolve_ref_opt(dir, name).map_err(|_| "unavailable");
    Ok((
        get(REF_MANIFEST)?.ok_or("denied")?,
        get(REF_FRONTIER_ACTIVE)?.ok_or("stale")?,
        get(RECEIPTS)?,
    ))
}

fn local(
    target: &super::state_backend::ResolvedStateRepoTarget,
    offset: usize,
    limit: usize,
) -> Observation<Page> {
    let dir = &target.local_state_dir;
    if dir.canonicalize().map_err(|_| "missing")? != *dir {
        return Err("denied");
    }
    let store = SidecarStateRepo::open(dir).map_err(|_| "denied")?;
    let single_host = store.remote_name().is_none();
    let store = store.local_only();
    let pinned = anchors(dir)?;
    let manifest = store.read_manifest().map_err(|_| "denied")?;
    if manifest.schema_version != SIDECAR_SCHEMA_VERSION
        || manifest.project_repo_name != target.project_repo_name
        || manifest.state_repo_name != target.state_repo_name
    {
        return Err("denied");
    }
    // Absence is not an empty frontier. Read by object id, then fence changes
    // to the manifest, active tasks and completion receipts as a group.
    let bytes = GitBatchReader::open(dir)
        .map_err(|_| "unavailable")?
        .read_blob(&pinned.1, "frontier/active.json")
        .map_err(|_| "unavailable")?
        .ok_or("stale")?;
    let frontier: ActiveFrontierState = serde_json::from_slice(&bytes).map_err(|_| "stale")?;
    if frontier.schema_version != SIDECAR_SCHEMA_VERSION
        || frontier
            .tasks
            .iter()
            .any(|(id, t)| id != &t.id || frontier.completed_ids.contains(id))
    {
        return Err("stale");
    }
    let total = frontier
        .tasks
        .len()
        .saturating_add(frontier.completed_ids.len());
    let leases = store.list_active_leases().map_err(|_| "unavailable")?;
    let mut by_id = std::collections::BTreeMap::new();
    for lease in &leases {
        if lease.plane != AuthorityPlane::ControlPlane
            || lease.schema_version != SIDECAR_SCHEMA_VERSION
            || !frontier.tasks.contains_key(&lease.task_id)
            || by_id.insert(&lease.task_id, lease).is_some()
        {
            return Err("stale");
        }
    }
    // Claim and heartbeat update separate refs. Frontier fields alone cannot
    // certify custody. Remote snapshots may describe work but cannot authorize
    // a new process with an offline lease.
    let mut tasks = Vec::with_capacity(limit);
    for task in frontier.tasks.values().skip(offset).take(limit) {
        let mut row = json!({
            "id": task.id, "title": task.title, "status": task.status,
            "priority": task.priority, "assigned_to": task.assigned_to,
            "revision": task.revision, "depends_on": task.depends_on,
            "blocks": task.blocks, "updated_at": format!("{}Z", task.updated_at)
        });
        if let Some(lease) = by_id.get(&task.id) {
            row["assigned_to"] = json!(lease.agent_id);
            row["revision"] = json!(task.revision.max(lease.revision));
            row["lease_generation"] = json!(lease.lease_generation);
            if task.status == "open" {
                row["status"] = json!("in_progress");
            }
            if single_host && lease.authority == LeaseAuthority::LocalSingleHost {
                row["local_lease_expires_at"] = json!(lease.lease_expires_at);
            }
        }
        tasks.push(row);
    }
    let mut complete = frontier.completed_ids.len() <= MAX_ARCHIVE;
    if tasks.len() < limit && !frontier.completed_ids.is_empty() {
        let receipts = store
            .list_completed_tasks(MAX_ARCHIVE)
            .map_err(|_| "unavailable")?;
        if receipts
            .iter()
            .any(|t| !frontier.completed_ids.contains(&t.task_id))
        {
            return Err("stale");
        }
        complete &= receipts.len() == frontier.completed_ids.len();
        let start = offset.saturating_sub(frontier.tasks.len());
        for t in receipts.iter().skip(start).take(limit - tasks.len()) {
            tasks.push(json!({
            "id":t.task_id,"title":t.title,"status":t.status,"priority":t.priority,
            "assigned_to":t.completed_by,"revision":t.final_revision,"lease_generation":t.lease_generation,
            "receipt_digest":t.proof_digest,"updated_at":format!("{}Z",t.completed_at)
            }));
        }
    }
    if anchors(dir)? != pinned || store.list_active_leases().map_err(|_| "unavailable")? != leases {
        return Err("stale");
    }
    let revision = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(pinned, leases)).map_err(|_| "unavailable")?)
    );
    Ok(Page {
        backend: "local",
        revision,
        total,
        complete,
        tasks,
    })
}
