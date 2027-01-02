use crate::cli::CloudRuntimeConfig;
use crate::core::backend::BackendSelection;
use crate::core::broker::DbBroker;
use crate::core::cloud_todo_operation::{
    self, Diagnostic as CloudTodoDiagnostic, Journal as CloudTodoJournal, OperationRecord, Outcome,
};
use crate::core::dactyl_todo::DactylTodoStore;
use crate::core::db::{Connection, OptionalExtension, Result as SqlResult, params, types::ToSql};
use crate::core::error;
use crate::core::external_action::{self, ExternalCapability};
use crate::core::fleet_coord::{
    self, ActiveClaimView, DEFAULT_CLAIM_LEASE_SECS, DependencyNodeView, DependencyReadiness,
    LeaseLifecycle, MAX_CLAIM_LEASE_SECS,
};
use crate::core::repo_identity::RepositoryIdentity;
use crate::core::schemas; // Import the new schemas module
use crate::core::storage::{Task as StorageTask, TodoStore};
use crate::core::store::Store;
use crate::core::work_claim;
use crate::plugins::container;
use crate::plugins::federation;
use crate::plugins::knowledge;
use crate::plugins::policy;
use crate::plugins::verify;
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::HashSet;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, IsTerminal};
use std::path::{Path, PathBuf};

#[path = "authoring.rs"]
pub(crate) mod authoring;
#[path = "legacy_todo_recovery.rs"]
mod legacy_todo_recovery;
#[path = "task_journal.rs"]
mod task_journal;
#[path = "todo_state.rs"]
mod todo_state;
pub use authoring::{
    AuthoringBindingInfo, CONTAINER_CANDIDATE_CUSTODY_FILENAME, ContainerCandidateCustody,
    OWNERSHIP_KIND_DECAPOD_MANAGED, OWNERSHIP_KIND_EXTERNALLY_PROVISIONED, admit_authoring,
    admit_external_authoring, check_authoring, detach_external_authoring,
    enforce_shared_resource_available, is_externally_provisioned_worktree,
    list_externally_provisioned_bindings, lookup_authoring_binding, release_authoring_binding,
    verify_host_live_claim_for_candidate,
};
pub(crate) use authoring::{authoring_actor_required_error, is_missing_or_unknown_actor};
#[cfg(test)]
pub(crate) use authoring::{test_current_agent_id_guard, test_current_agent_id_override};
pub use task_journal::{
    VerifyBudget as TaskJournalVerifyBudget, VerifyCursor as TaskJournalVerifyCursor,
};

/// Bootstrap-only recovery: the CLI authenticates apply requests before calling
/// this crate-private kernel entrypoint. Local policy is rechecked by the owner.
pub(crate) use legacy_todo_recovery::LegacyRecoveryOptions;

pub(crate) fn reconcile_legacy_todo_with_options(
    root: &Path,
    actor: &str,
    options: legacy_todo_recovery::LegacyRecoveryOptions<'_>,
) -> Result<JsonValue, error::DecapodError> {
    legacy_todo_recovery::run_with_options(root, actor, options)
}

pub(crate) fn guard_pending_legacy_reconciliation(root: &Path) -> Result<(), error::DecapodError> {
    if crate::core::state_runtime::is_memoria_backed_store_root(root) {
        return Ok(());
    }
    legacy_todo_recovery::guard_pending(root)
}

/// Snapshot-consistent, keyset-paged task journal verification (`#1630` `F5`).
pub fn verify_task_journal_with_budget(
    conn: &Connection,
    budget: &TaskJournalVerifyBudget,
    cursor: Option<&TaskJournalVerifyCursor>,
) -> Result<JsonValue, error::DecapodError> {
    task_journal::verify_with_budget(conn, budget, cursor)
}

/// The original task contract and custody captured before full validation.
/// Revision changes are accepted only through the independently checked journal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalTaskBinding {
    pub task_id: String,
    pub revision: i64,
    pub status: String,
    pub contract_digest: String,
    pub checkpoint_digest: String,
    pub assignee: String,
    pub lease_generation: i64,
}

impl HistoricalTaskBinding {
    /// True when task identity, revision, status, proof contract, assignee, and
    /// lease generation are identical (ignoring `checkpoint_digest`, which
    /// advances on same-generation `todo.heartbeat` TTL extensions).
    pub(crate) fn same_custody_authority(&self, other: &Self) -> bool {
        self.task_id == other.task_id
            && self.revision == other.revision
            && self.status == other.status
            && self.contract_digest == other.contract_digest
            && self.assignee == other.assignee
            && self.lease_generation == other.lease_generation
    }
}

pub(crate) fn check_validation_binding_state(
    store_root: &Path,
    binding: &HistoricalTaskBinding,
    allow_lifecycle_progress: bool,
) -> Result<(), error::DecapodError> {
    let sidecar = todo_state::state_runtime(store_root)?.ok_or_else(|| {
        error::DecapodError::ValidationError(
            "VALIDATION_HISTORY_BACKEND_UNSUPPORTED: sidecar state runtime unavailable".into(),
        )
    })?;
    todo_state::check_validation_binding_state(&sidecar, binding, allow_lifecycle_progress)
}

pub(crate) fn capture_requirement_binding_state(
    store_root: &Path,
    task_id: &str,
) -> Result<Option<(String, String)>, error::DecapodError> {
    let Some(sidecar) = todo_state::state_runtime(store_root)? else {
        return Ok(None);
    };
    todo_state::capture_requirement_binding_state(&sidecar, task_id)
}

pub(crate) fn capture_validation_binding(
    store_root: &Path,
    task_id: &str,
) -> Result<HistoricalTaskBinding, error::DecapodError> {
    capture_validation_binding_at(store_root, task_id, &now_iso())
}

pub(crate) fn capture_validation_binding_at(
    store_root: &Path,
    task_id: &str,
    now_ts: &str,
) -> Result<HistoricalTaskBinding, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(store_root)? {
        return todo_state::capture_validation_binding_state(&sidecar, task_id);
    }
    let broker = DbBroker::new(store_root);
    broker.with_conn(
        &todo_db_path(store_root),
        "decapod",
        None,
        "validation.history.task_binding",
        |conn| task_journal::capture_validation_binding_at(conn, task_id, now_ts),
    )
}

/// How `validate` reacts when the active claim lease is shorter than the
/// validation budget.
///
/// The default is a read-only advisory. The explicit renew mode can extend
/// the active claim deadline through a same-generation heartbeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ValidationLeaseTtlMode {
    /// Read-only: report an advisory and continue without mutating custody.
    Warn,
    /// Read-only: fail fast with `VALIDATION_LEASE_TTL_INSUFFICIENT`.
    Strict,
    /// Explicit opt-in to same-holder heartbeat before capture.
    Renew,
}

impl ValidationLeaseTtlMode {
    /// Parses `DECAPOD_VALIDATE_LEASE_TTL` (`warn` | `strict` | `renew`).
    /// Unknown values fall back to the non-mutating `Warn` mode.
    pub(crate) fn from_env_value(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("strict") => Self::Strict,
            Some("renew") => Self::Renew,
            _ => Self::Warn,
        }
    }
}

/// Outcome of the pre-capture lease TTL guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ValidationLeaseTtl {
    /// Remaining lease covers the validation budget.
    Sufficient { remaining_secs: u64 },
    /// Remaining lease is shorter than the budget; custody was not mutated.
    Low {
        remaining_secs: u64,
        required_secs: u64,
        advisory: String,
    },
    /// Lease was renewed by explicit operator opt-in.
    Renewed { lease_secs: u64 },
}

/// Receipt returned when an inline validation poll-loop heartbeat extends the
/// active lease under exact `(agent_id, task_id, lease_generation)` fencing (#2907).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidationLeaseHeartbeatReceipt {
    pub task_id: String,
    pub agent_id: String,
    pub lease_generation: i64,
    pub lease_expires_at: String,
    pub extended: bool,
}

/// Renew the active task lease heartbeat inline during remote CI polling strictly
/// when the exact `(agent_id, task_id, expected_generation)` still holds the lease (#2907).
/// Fails closed with `TASK_LIFECYCLE_CUSTODY_CHANGED` on foreign takeover, release,
/// generation bump, or expiry.
pub(crate) fn heartbeat_validation_lease_for_actor(
    store_root: &Path,
    task_id: &str,
    agent_id: &str,
    expected_generation: i64,
    lease_seconds: Option<u64>,
) -> Result<ValidationLeaseHeartbeatReceipt, error::DecapodError> {
    heartbeat_validation_lease_for_actor_at(
        store_root,
        task_id,
        agent_id,
        expected_generation,
        lease_seconds,
        &now_iso(),
    )
}

pub(crate) fn heartbeat_validation_lease_for_actor_at(
    store_root: &Path,
    task_id: &str,
    agent_id: &str,
    expected_generation: i64,
    lease_seconds: Option<u64>,
    now_ts: &str,
) -> Result<ValidationLeaseHeartbeatReceipt, error::DecapodError> {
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
    if let Some(sidecar) = todo_state::state_runtime(store_root)? {
        return todo_state::heartbeat_validation_lease_state_at(
            &sidecar,
            task_id,
            agent_id,
            expected_generation,
            lease_seconds,
            now_ts,
        );
    }
    let response = heartbeat_claim_lease_for_authenticated_actor_at(
        store_root,
        task_id,
        agent_id,
        lease_seconds,
        Some(expected_generation),
        now_ts,
    )
    .map_err(|err| custody_err(err.to_string()))?;
    let result = response
        .get("result")
        .ok_or_else(|| custody_err("missing heartbeat result payload".into()))?;
    let lease_generation = result
        .get("lease_generation")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| custody_err("missing heartbeat lease_generation".into()))?;
    if lease_generation != expected_generation {
        return Err(custody_err(format!(
            "unexpected lease generation {lease_generation} (expected {expected_generation})"
        )));
    }
    let lease_expires_at = result
        .get("lease_expires_at")
        .and_then(|v| v.as_str())
        .ok_or_else(|| custody_err("missing heartbeat lease_expires_at".into()))?
        .to_string();
    let extended = result
        .get("extended")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Ok(ValidationLeaseHeartbeatReceipt {
        task_id: task_id.to_string(),
        agent_id: agent_id.to_string(),
        lease_generation,
        lease_expires_at,
        extended,
    })
}

/// Guard against mid-validation `VALIDATION_HISTORY_TASK_STALE` by checking the
/// remaining exclusive lease TTL before expensive validation starts. Only the
/// explicit `Renew` mode mutates custody.
#[allow(dead_code)]
pub(crate) fn ensure_validation_lease_ttl(
    store_root: &Path,
    task_id: &str,
    min_remaining_secs: u64,
    mode: ValidationLeaseTtlMode,
) -> Result<ValidationLeaseTtl, error::DecapodError> {
    ensure_validation_lease_ttl_for_actor(
        store_root,
        task_id,
        &crate::current_agent_id(),
        min_remaining_secs,
        mode,
    )
}

pub(crate) fn ensure_validation_lease_ttl_for_actor(
    store_root: &Path,
    task_id: &str,
    agent_id: &str,
    min_remaining_secs: u64,
    mode: ValidationLeaseTtlMode,
) -> Result<ValidationLeaseTtl, error::DecapodError> {
    let broker = DbBroker::new(store_root).with_caller_agent_id(agent_id);
    if let Some(sidecar) = todo_state::state_runtime(store_root)? {
        return todo_state::ensure_validation_lease_ttl_state(
            &sidecar,
            task_id,
            agent_id,
            min_remaining_secs,
            mode,
        );
    }
    let now_ts = now_iso();
    let now_secs = parse_epoch_z(&now_ts).unwrap_or_else(now_unix_secs);
    let required_secs = min_remaining_secs.clamp(1, MAX_CLAIM_LEASE_SECS);
    let (status, remaining_secs, lease_generation) = broker.with_conn(
        &todo_db_path(store_root),
        "decapod",
        None,
        "validation.history.lease_ttl_check",
        |conn| {
            let row: Option<(String, String, Option<String>, i64, String)> = conn
                .query_row(
                    "SELECT status, assigned_to, lease_expires_at, COALESCE(lease_generation, 0),
                            COALESCE(lease_lifecycle, '')
                     FROM tasks WHERE id = ?1",
                    [task_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;
            let Some((status, assigned_to, lease_expires_at, lease_generation, lease_lifecycle)) =
                row
            else {
                return Err(error::DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_UNBOUND: TASK_EXCLUSIVE_CUSTODY_REQUIRED: validation requires current exclusive task custody".into(),
                ));
            };
            if assigned_to.is_empty()
                || assigned_to != agent_id
                || !matches!(status.as_str(), "open" | "in_progress" | "done")
                || lease_generation <= 0
                || !LeaseLifecycle::parse(Some(&lease_lifecycle)).holds_exclusive_custody()
                || fleet_coord::lease_state(lease_expires_at.as_deref(), &now_ts)
                    != fleet_coord::LeaseState::Active
            {
                return Err(error::DecapodError::ValidationError(
                    "VALIDATION_HISTORY_TASK_UNBOUND: TASK_EXCLUSIVE_CUSTODY_REQUIRED: validation requires current exclusive task custody".into(),
                ));
            }
            let expires_secs = lease_expires_at
                .as_deref()
                .and_then(fleet_coord::parse_epoch_z)
                .unwrap_or(0);
            Ok((status, expires_secs.saturating_sub(now_secs), lease_generation))
        },
    )?;
    if remaining_secs >= required_secs {
        return Ok(ValidationLeaseTtl::Sufficient { remaining_secs });
    }
    let renew_hint = format!(
        "run `decapod todo renew --heartbeat --id {task_id} --lease-seconds {required_secs}` before running validation (avoid `todo renew` after validation, as a new lease generation invalidates the recorded binding; complete an already-merged candidate with `decapod todo done --id {task_id} --validated --commit <sha>`)"
    );
    match mode {
        ValidationLeaseTtlMode::Warn => {
            return Ok(ValidationLeaseTtl::Low {
                remaining_secs,
                required_secs,
                advisory: format!(
                    "VALIDATION_LEASE_TTL_LOW: remaining task claim lease ({remaining_secs}s) for '{task_id}' is shorter than the validation budget ({required_secs}s); validation continues without mutating custody, but a lease that expires mid-run fails with VALIDATION_HISTORY_TASK_STALE; {renew_hint}"
                ),
            });
        }
        ValidationLeaseTtlMode::Strict => {
            return Err(error::DecapodError::ValidationError(format!(
                "VALIDATION_LEASE_TTL_INSUFFICIENT: remaining task claim lease ({remaining_secs}s) for '{task_id}' is shorter than validation budget ({required_secs}s); {renew_hint}"
            )));
        }
        ValidationLeaseTtlMode::Renew if status == "done" => {
            return Err(error::DecapodError::ValidationError(format!(
                "VALIDATION_LEASE_TTL_INSUFFICIENT: remaining task claim lease ({remaining_secs}s) for '{task_id}' is shorter than validation budget ({required_secs}s) and a done task cannot be renewed"
            )));
        }
        ValidationLeaseTtlMode::Renew => {}
    }
    let renew_secs = required_secs.clamp(DEFAULT_CLAIM_LEASE_SECS, MAX_CLAIM_LEASE_SECS);
    heartbeat_claim_lease_for_authenticated_actor_at(
        store_root,
        task_id,
        agent_id,
        Some(renew_secs),
        Some(lease_generation),
        &now_iso(),
    )
        .map_err(|detail| error::DecapodError::ValidationError(format!(
            "VALIDATION_LEASE_TTL_INSUFFICIENT: remaining task claim lease ({remaining_secs}s) for '{task_id}' is shorter than validation budget ({required_secs}s) and explicit renewal failed: {detail}"
        )))?;
    Ok(ValidationLeaseTtl::Renewed {
        lease_secs: renew_secs,
    })
}

pub(crate) fn ensure_task_full_validation_plan_on_conn(
    conn: &Connection,
    task_id: &str,
) -> Result<(), error::DecapodError> {
    task_journal::ensure_task_full_validation_plan(conn, task_id)
}

pub(crate) fn ensure_task_full_validation_plan(
    store_root: &Path,
    task_id: &str,
) -> Result<(), error::DecapodError> {
    let broker = DbBroker::new(store_root);
    if let Some(sidecar) = todo_state::state_runtime(store_root)? {
        use crate::core::state_backend::FrontierTodoStore;
        let Some(_) = sidecar.get_task(task_id)? else {
            return Err(error::DecapodError::NotFound(format!(
                "task '{task_id}' not found in sidecar frontier"
            )));
        };
        return Ok(());
    }
    broker.with_conn(
        &todo_db_path(store_root),
        "decapod",
        None,
        "validation.workunit.task_plan.check",
        |conn| ensure_task_full_validation_plan_on_conn(conn, task_id),
    )
}

pub(crate) fn check_validation_binding_on_conn(
    conn: &Connection,
    binding: &HistoricalTaskBinding,
    allow_lifecycle_progress: bool,
) -> Result<(), error::DecapodError> {
    check_validation_binding_at_on_conn(conn, binding, allow_lifecycle_progress, &now_iso())
}

pub(crate) fn check_validation_binding_at_on_conn(
    conn: &Connection,
    binding: &HistoricalTaskBinding,
    allow_lifecycle_progress: bool,
    now_ts: &str,
) -> Result<(), error::DecapodError> {
    task_journal::check_validation_binding_at(conn, binding, allow_lifecycle_progress, now_ts)
}

/// Task IDs are selected under the same write transaction as their mutation.
/// New-task discovery uses only this transaction's task.add event range.
pub(crate) enum TaskJournalSelection {
    Ids(Vec<String>),
    NewTasks,
    OwnedBy(Vec<String>),
    CheckoutOwnedBy {
        actors: Vec<String>,
        checkout: crate::core::workspace::CheckoutIdentity,
    },
}

pub(crate) fn with_task_journal<F, R>(
    broker: &DbBroker,
    db_path: &Path,
    actor: &str,
    intent_ref: Option<&str>,
    operation: &str,
    selection: TaskJournalSelection,
    f: F,
) -> Result<R, error::DecapodError>
where
    F: FnOnce(&Connection) -> Result<R, error::DecapodError>,
{
    let actor = if actor == "decapod" {
        mutation_actor(None)
    } else {
        actor.to_owned()
    };
    broker.with_transaction(db_path, &actor, intent_ref, operation, |conn| {
        ensure_schema(conn)?;
        let mut ids = match &selection {
            TaskJournalSelection::Ids(ids) => ids.clone(),
            TaskJournalSelection::NewTasks => Vec::new(),
            TaskJournalSelection::OwnedBy(agents) => {
                let mut ids = Vec::new();
                for agent in agents {
                    let mut stmt = conn.prepare("SELECT id FROM tasks WHERE assigned_to=?1 OR id IN (SELECT task_id FROM task_owners WHERE agent_id=?1) ORDER BY id LIMIT 10001")?;
                    let rows = stmt.query_map([agent], |r| r.get::<_, String>(0))?;
                    for row in rows { ids.push(row?); }
                    if ids.len() > 10_000 { return Err(error::DecapodError::ValidationError("TASK_JOURNAL_LIMIT: cleanup task selection exceeds bounded limit".into())); }
                }
                ids
            }
            TaskJournalSelection::CheckoutOwnedBy { actors, checkout } => {
                checkout_session_task(conn, checkout)?
                    .filter(|(_, owner)| actors.contains(owner))
                    .map(|(id, _)| vec![id])
                    .unwrap_or_default()
            }
        };
        ids.sort(); ids.dedup();
        for id in &ids {
            task_journal::transfer::ensure_not_exported(conn, id)?;
        }
        let before = task_journal::capture_selected(conn, &ids)?;
        let watermark = task_journal::watermark(conn)?;
        let result = f(conn)?;
        if matches!(selection, TaskJournalSelection::NewTasks) {
            let mut stmt = conn.prepare("SELECT DISTINCT subject_id FROM events WHERE stream='todo' AND event_type='task.add' AND seq>?1 ORDER BY subject_id LIMIT 10001")?;
            let rows = stmt.query_map([watermark], |r| r.get::<_, String>(0))?;
            ids = rows.collect::<Result<Vec<_>, _>>()?;
        }
        task_journal::record_changes(conn, &before, &ids, watermark, operation, &actor)?;
        Ok(result)
    })
}

/// Shared by the historical migration owner. A post-genesis repair must be an
/// explicit versioned journal transition, never an implicit schema side effect.
pub(crate) fn has_task_journal(conn: &Connection) -> Result<bool, error::DecapodError> {
    if !conn.has_table("events")? {
        return Ok(false);
    }
    Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE stream='todo' AND event_type='task.journal.checkpoint')", [], |r| r.get(0))?)
}

pub(crate) fn refuse_task_journal_migration(
    conn: &Connection,
    operation: &str,
) -> Result<(), error::DecapodError> {
    if has_task_journal(conn)? {
        return Err(error::DecapodError::ValidationError(format!(
            "TASK_JOURNAL_MIGRATION_REQUIRED: {operation} would change journaled task authority; preserve the store and use an explicit versioned recovery migration"
        )));
    }
    Ok(())
}

pub(crate) fn guard_task_schema_initialization(
    conn: &Connection,
) -> Result<(), error::DecapodError> {
    if !has_task_journal(conn)? {
        return Ok(());
    }
    task_journal::check_schema(conn)?;
    let version: Option<String> = if conn.has_table("meta")? {
        conn.query_row(
            "SELECT value FROM meta WHERE namespace=?1 AND key='schema_version'",
            [schemas::TODO_META_NAMESPACE],
            |r| r.get(0),
        )
        .optional()?
    } else {
        None
    };
    let duplicate_owners: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_owners GROUP BY task_id,agent_id HAVING count(*)>1)",
        [],
        |r| r.get(0),
    )?;
    if version.as_deref().and_then(|v| v.parse::<u32>().ok()) != Some(schemas::TODO_SCHEMA_VERSION)
        || duplicate_owners
    {
        return Err(error::DecapodError::ValidationError("TASK_JOURNAL_MIGRATION_REQUIRED: initialization would repair journaled task state; preserve the store for explicit versioned recovery".into()));
    }
    Ok(())
}

fn bound_execution_custody_reads(conn: &Connection) -> Result<(), error::DecapodError> {
    // Readiness owns graph semantics. Bound all of the strings it materializes,
    // including dependency proof artifacts, before entering that shared owner.
    let (tasks, bytes): (i64,i64) = conn.query_row(
        "SELECT count(*),COALESCE(sum(COALESCE(length(CAST(id AS BLOB)),0)+COALESCE(length(CAST(depends_on AS BLOB)),0)+COALESCE(length(CAST(status AS BLOB)),0)+COALESCE(length(CAST(assigned_to AS BLOB)),0)+COALESCE(length(CAST(lease_expires_at AS BLOB)),0)+COALESCE(length(CAST(lease_lifecycle AS BLOB)),0)+COALESCE(length(CAST(intent_anchor AS BLOB)),0)+COALESCE(length(CAST(scope AS BLOB)),0)+COALESCE(length(CAST(dir_path AS BLOB)),0)),0) FROM tasks", [], |r| Ok((r.get(0)?,r.get(1)?)),
    )?;
    let (proofs, proof_bytes): (i64,i64) = conn.query_row(
        "SELECT count(*),COALESCE(sum(COALESCE(length(CAST(todo_id AS BLOB)),0)+COALESCE(length(CAST(last_verified_status AS BLOB)),0)+COALESCE(length(CAST(verification_artifacts AS BLOB)),0)),0) FROM task_verification", [], |r| Ok((r.get(0)?,r.get(1)?)),
    )?;
    if tasks > 10_000
        || proofs > 10_000
        || bytes
            .checked_add(proof_bytes)
            .is_none_or(|n| n > 32 * 1024 * 1024)
    {
        return Err(error::DecapodError::ValidationError(
            "EXECUTION_CUSTODY_LIMIT: dependency authority exceeds bounded task/proof read limit"
                .into(),
        ));
    }
    Ok(())
}

/// Capture live local task custody using the existing task/dependency authorities.
/// `root` is the store data root (the same root accepted by `get_task`).
/// The shared read lock spans every query; no schema repair or broker event runs.
pub fn capture_execution_custody(
    root: &Path,
    task_id: &str,
    actor: &str,
) -> Result<JsonValue, error::DecapodError> {
    capture_execution_custody_inner(root, task_id, actor, false)
}

pub(crate) fn capture_execution_custody_binding(
    root: &Path,
    task_id: &str,
    actor: &str,
) -> Result<JsonValue, error::DecapodError> {
    capture_execution_custody_inner(root, task_id, actor, true)
}

fn capture_execution_custody_inner(
    root: &Path,
    task_id: &str,
    actor: &str,
    bind_checkpoint: bool,
) -> Result<JsonValue, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::capture_execution_custody_state(
            &sidecar,
            task_id,
            actor,
            bind_checkpoint,
        );
    }
    let path = todo_db_path(root);
    let conn = crate::core::db::db_connect_for_validate(path.to_str().ok_or_else(|| {
        error::DecapodError::ValidationError("task database path is not UTF-8".into())
    })?)?;
    bound_execution_custody_reads(&conn)?;
    let heartbeat_anchor = task_journal::check_execution_authority(&conn, task_id)?;
    type ExecutionCustodyRow = (
        String,
        i64,
        String,
        i64,
        Option<String>,
        String,
        String,
        String,
        String,
    );
    let row: Option<ExecutionCustodyRow> = conn.query_row(
        "SELECT status,revision,COALESCE(assigned_to,''),COALESCE(lease_generation,0),lease_expires_at,COALESCE(lease_lifecycle,''),COALESCE(intent_anchor,''),scope,dir_path FROM tasks WHERE id=?1",
        [task_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?)),
    ).optional()?;
    let (status, revision, assignee, generation, expiry, lifecycle, anchor, scope, dir_path) = row
        .ok_or_else(|| {
            error::DecapodError::ValidationError("EXECUTION_CUSTODY_MISSING: task is absent".into())
        })?;
    if actor.trim().is_empty()
        || assignee != actor
        || generation <= 0
        || revision < 0
        || !matches!(status.as_str(), "open" | "in_progress")
        || !LeaseLifecycle::parse(Some(&lifecycle)).holds_exclusive_custody()
        || fleet_coord::lease_state(expiry.as_deref(), &now_iso())
            != fleet_coord::LeaseState::Active
    {
        return Err(error::DecapodError::ValidationError("EXECUTION_CUSTODY_STALE: task requires the requesting actor's current active exclusive lease".into()));
    }
    let dependencies = load_dependency_readiness(&conn, task_id)?;
    if !dependencies.is_ready() {
        return Err(error::DecapodError::ValidationError(format!(
            "EXECUTION_DEPENDENCIES_BLOCKED: {}",
            serde_json::to_string(&dependencies)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        )));
    }
    // Keep the digest compatible with checkpoints captured before the first
    // heartbeat. The active-custody test above always checks the actual expiry.
    let bound_expiry = if bind_checkpoint {
        heartbeat_anchor.or(expiry)
    } else {
        expiry
    };
    Ok(
        serde_json::json!({"task_id":task_id,"status":status,"revision":revision,"assignee":assignee,
        "lease_generation":generation,"lease_expires_at":bound_expiry,"lease_lifecycle":lifecycle,
        "intent_anchor":anchor,"scope":scope,"dir_path":dir_path,"dependency_readiness":dependencies}),
    )
}

/// Explicitly establish current-state baselines; legacy events are not replayed.
/// Compatibility entrypoint for a single reviewed historical gap.
pub fn task_journal_checkpoint(
    root: &Path,
    gap: Option<(String, String)>,
) -> Result<JsonValue, error::DecapodError> {
    task_journal_checkpoint_many(root, gap.into_iter().collect())
}

/// Accept multiple independently reviewed historical gaps atomically (#1581).
pub fn task_journal_checkpoint_many(
    root: &Path,
    gaps: Vec<(String, String)>,
) -> Result<JsonValue, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Err(error::DecapodError::NotImplemented("task journal requires the local canonical task schema; cloud mode never falls back locally".into()));
    }
    let actor = mutation_actor(None);
    let rbac_digest = if gaps.is_empty() {
        None
    } else {
        Some(policy::authorize_rbac_exception(
            root,
            &actor,
            "todo.journal.repair",
        )?)
    };
    broker.with_transaction(
        &todo_db_path(root),
        &actor,
        None,
        "todo.journal.checkpoint",
        |conn| {
            ensure_schema(conn)?;
            let result = task_journal::checkpoint_with_gaps(conn, &actor, &gaps)?;
            if let Some(config_digest) = &rbac_digest {
                crate::core::events::append_on_conn(
                    conn,
                    crate::core::events::TODO,
                    &serde_json::json!({
                        "ts": now_iso(),
                        "event_id": crate::core::ulid::new_ulid(),
                        "event_type": "policy.rbac.exception_used",
                        "status": "success",
                        "actor": actor,
                        "payload": {
                            "permission": "todo.journal.repair",
                            "config_digest": config_digest,
                            "task_ids": gaps.iter().map(|(id, _)| id).collect::<Vec<_>>(),
                            "identity_assurance": "cooperative_not_authenticated"
                        }
                    }),
                )?;
            }
            Ok(result)
        },
    )
}

/// Read-only verification, including digest and source completeness diagnostics.
pub fn task_journal_verify(root: &Path) -> Result<JsonValue, error::DecapodError> {
    if DbBroker::new(root).is_cloud() {
        return Err(error::DecapodError::NotImplemented("task journal requires the local canonical task schema; cloud mode never falls back locally".into()));
    }
    let path = todo_db_path(root);
    let _ = path.to_str().ok_or_else(|| {
        error::DecapodError::ValidationError("task database path is not UTF-8".into())
    })?;
    crate::core::pool::global_pool().with_read(&path, task_journal::verify)
}

pub fn task_journal_restore(
    root: &Path,
    expected_current_digest: &str,
) -> Result<JsonValue, error::DecapodError> {
    let broker = DbBroker::new(root);
    if broker.is_cloud() {
        return Err(error::DecapodError::NotImplemented("task journal requires the local canonical task schema; cloud mode never falls back locally".into()));
    }
    let path = todo_db_path(root);
    let actor = mutation_actor(None);
    let result = broker.with_transaction(&path, &actor, None, "todo.journal.restore", |conn| {
        // Recovery must not repair schema or rewrite evidence before comparison.
        let result = task_journal::restore(conn, expected_current_digest)?;
        if result["restored_tasks"].as_array().is_some_and(|ids| !ids.is_empty()) {
            crate::core::events::append_on_conn(conn, crate::core::events::TODO, &serde_json::json!({
                "ts": now_iso(), "event_id": crate::core::ulid::new_ulid(),
                "event_type": "task.journal.restored", "status": "success", "actor": actor,
                "payload": {"expected_current_digest": expected_current_digest, "current_digest": result["current_digest"], "restored_tasks": result["restored_tasks"], "proof_policy": "preserve_bytes_no_refresh"}
            }))?;
        }
        Ok(result)
    })?;
    if let Some(ids) = result["restored_tasks"].as_array() {
        for id in ids.iter().filter_map(JsonValue::as_str) {
            let _ = DbBroker::cache_invalidate_key(&path, CLAIM_STATUS_CACHE_SCOPE, id);
        }
    }
    Ok(result)
}

#[derive(Subcommand, Debug)]
pub enum TodoJournalCommand {
    /// Review mixed TODO input; explicitly prepare/apply, quarantine, export, or
    /// opt-in import missing non-conflicting legacy tasks without silent overwrites (#1657).
    ReconcileLegacy {
        #[clap(long)]
        expected_review: Option<String>,
        /// Persist the versioned operation intent without retiring the input.
        #[clap(long, requires = "expected_review", conflicts_with_all = ["quarantine", "import_missing"])]
        prepare_only: bool,
        /// Explicitly quarantine any reviewed legacy store to an archive without touching canonical state.
        #[clap(long, requires = "expected_review", conflicts_with_all = ["prepare_only", "import_missing"])]
        quarantine: bool,
        /// Explicitly import only non-conflicting legacy tasks absent from canonical state into the task journal.
        #[clap(long = "import-missing", requires = "expected_review", conflicts_with_all = ["prepare_only", "quarantine"])]
        import_missing: bool,
        /// Non-destructively export a deterministic JSON inspection bundle of the legacy store to a new file.
        #[clap(long = "export", value_name = "PATH")]
        export: Option<PathBuf>,
    },
    /// Observe current state as an explicit versioned baseline.
    Checkpoint {
        /// Accept a reviewed historical gap for a task. Repeat this flag for
        /// multiple tasks; all gap receipts and checkpoints commit atomically.
        #[clap(long)]
        accept_historical_gap: Vec<String>,
        /// Reviewed reason required with any --accept-historical-gap.
        #[clap(long)]
        reason: Option<String>,
    },
    /// Verify journal and current projection without mutation.
    Verify,
    /// Restore absent or known-predecessor state after reviewing its digest.
    Restore {
        #[clap(long)]
        expected_current_digest: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum TodoTransferCommand {
    /// Seal a yielded standalone task and export its bounded history.
    Export {
        #[clap(long)]
        id: String,
        #[clap(long)]
        to: String,
        #[clap(long)]
        output: PathBuf,
    },
    /// Republish an already sealed export after interrupted file publication.
    Recover {
        #[clap(long)]
        id: String,
        #[clap(long)]
        transfer_id: String,
        #[clap(long)]
        output: PathBuf,
    },
    /// Import reviewed source custody; a digest alone does not authenticate it.
    Import {
        #[clap(long)]
        input: PathBuf,
        #[clap(long)]
        expected_digest: String,
        /// Operator confirms source yield/export and digest via a trusted channel.
        #[clap(long, required = true)]
        accept_source_transfer: bool,
    },
}

const AGENT_EVICT_TIMEOUT_SECS: u64 = DEFAULT_CLAIM_LEASE_SECS;
const CLAIM_STATUS_CACHE_SCOPE: &str = "todo.claim.status";
const CLAIM_STATUS_CACHE_TTL_SECS: u64 = 15;

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum OutputFormat {
    Text,
    Json,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
pub enum ClaimMode {
    Exclusive,
    Shared,
}

#[derive(Debug, Clone, Default)]
pub struct WorkClaimVerification {
    pub last_verified_status: Option<String>,
    pub verification_artifacts: Option<JsonValue>,
}

/// A persisted pass proves only the exact task identity and revision captured.
/// Legacy or malformed artifacts remain audit evidence, never current authority.
pub(crate) fn verification_binding_matches(
    artifacts: Option<&JsonValue>,
    task_id: &str,
    revision: i64,
) -> bool {
    revision >= 0
        && artifacts
            .and_then(|value| value.get("task_id"))
            .and_then(JsonValue::as_str)
            == Some(task_id)
        && artifacts
            .and_then(|value| value.get("task_revision"))
            .and_then(JsonValue::as_i64)
            == Some(revision)
}

pub(crate) fn effective_verification_status<'a>(
    status: Option<&'a str>,
    artifacts: Option<&JsonValue>,
    task_id: &str,
    revision: i64,
) -> Option<&'a str> {
    let pass_like = status.is_some_and(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "pass" | "passed" | "verified"
        )
    });
    if pass_like && !verification_binding_matches(artifacts, task_id, revision) {
        return Some("stale");
    }
    if pass_like && !artifacts.is_some_and(crate::core::governed_transition::substantive_task_proof)
    {
        return Some("unproven");
    }
    status
}

#[derive(Parser, Debug)]
#[clap(name = "todo", about = "Manage TODO tasks within the Decapod system.")]
pub struct TodoCli {
    /// Output format for this command group.
    #[clap(long, global = true, value_enum, default_value = "text")]
    format: OutputFormat,
    /// Resume a cloud add using the token returned by its original attempt.
    #[clap(long, global = true)]
    operation_id: Option<String>,
    /// External ticket/prompt intent URI (github:, jira:, linear:, gitlab:, shortcut:, servicenow:, prompt:) validated fail-closed via prompt safety before todo add (#2464).
    #[clap(long, global = true)]
    external_intent_uri: Option<String>,
    /// Sync policy for external intent intake (`intake_only` | `mirror_verified_status`) when `--external-intent-uri` is provided (#2464).
    #[clap(long, global = true)]
    sync_policy: Option<String>,
    #[clap(subcommand)]
    command: TodoCommand,
}

pub(crate) struct LegacyReconciliationRequest<'a> {
    pub(crate) expected_review: Option<&'a str>,
    pub(crate) prepare_only: bool,
    pub(crate) quarantine: bool,
    pub(crate) import_missing: bool,
    pub(crate) export: Option<&'a Path>,
    pub(crate) has_operation_id: bool,
}

impl TodoCli {
    pub(crate) fn requires_explicit_actor_without_override(&self) -> bool {
        match &self.command {
            TodoCommand::Claim { agent, .. }
            | TodoCommand::Renew { agent, .. }
            | TodoCommand::Yield { agent, .. } => {
                agent.as_deref().is_none_or(is_missing_or_unknown_actor)
            }
            TodoCommand::Release { .. }
            | TodoCommand::Handoff { .. }
            | TodoCommand::Done { .. }
            | TodoCommand::Archive { .. } => true,
            _ => false,
        }
    }

    pub(crate) fn legacy_reconciliation_request(&self) -> Option<LegacyReconciliationRequest<'_>> {
        match &self.command {
            TodoCommand::Journal {
                command:
                    TodoJournalCommand::ReconcileLegacy {
                        expected_review,
                        prepare_only,
                        quarantine,
                        import_missing,
                        export,
                    },
            } => Some(LegacyReconciliationRequest {
                expected_review: expected_review.as_deref(),
                prepare_only: *prepare_only,
                quarantine: *quarantine,
                import_missing: *import_missing,
                export: export.as_deref(),
                has_operation_id: self.operation_id.is_some(),
            }),
            _ => None,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum TodoCommand {
    /// Inspect non-secret machine-local cloud operation receipts after interruption.
    Operations,
    /// Add a new task.
    Add {
        /// Task title (positional argument)
        #[clap(value_name = "TITLE")]
        title: String,
        #[clap(long, default_value = "")]
        description: String,
        #[clap(long, default_value = "medium", value_parser = validate_priority)]
        priority: String,
        #[clap(long, default_value = "")]
        tags: String,
        #[clap(long, default_value = "")]
        owner: String,
        #[clap(long)]
        due: Option<String>,
        #[clap(long, default_value = "")]
        r#ref: String,
        #[clap(long, default_value = "")]
        scope: String,
        #[clap(long)]
        dir: Option<String>,
        #[clap(long, default_value = "")]
        depends_on: String,
        #[clap(long, default_value = "")]
        blocks: String,
        #[clap(long)]
        parent: Option<String>,
        /// Mark task as one-shot (1) or recurring (0)
        #[clap(long, default_value = "0")]
        one_shot: i32,
    },
    /// List tasks.
    List {
        #[clap(long, default_value = "open")]
        status: String,
        #[clap(long)]
        scope: Option<String>,
        #[clap(long)]
        tags: Option<String>,
        #[clap(long)]
        title_search: Option<String>,
        #[clap(long)]
        dir: Option<String>,
    },
    /// Get a task by ID.
    Get {
        #[clap(long)]
        id: String,
    },
    /// Show a task by ID (compat alias for get).
    Show {
        /// Task ID (supports `--id <ID>` or positional `<ID>`).
        #[clap(long)]
        id: Option<String>,
        /// Task ID positional fallback.
        #[clap(value_name = "ID")]
        id_positional: Option<String>,
    },
    /// Mark a task done.
    Done {
        /// Task ID (supports `--id <ID>` or positional `<ID>`).
        #[clap(long)]
        id: Option<String>,
        /// Task ID positional fallback.
        #[clap(value_name = "ID")]
        id_positional: Option<String>,
        /// Capture verification artifacts and proof baseline while marking done.
        #[clap(long)]
        validated: bool,
        /// Reuse full validation recorded for this exact accepted source commit.
        #[clap(
            long,
            requires = "validated",
            conflicts_with = "artifact",
            value_name = "SHA"
        )]
        commit: Option<String>,
        /// File path(s) to hash for drift detection. Defaults to AGENTS.md when --validated is set.
        #[clap(long = "artifact")]
        artifact: Vec<String>,
        /// Require the task to be at this exact authoritative revision before completing (#2126).
        #[clap(long)]
        expected_revision: Option<i64>,
    },
    /// Archive a task (keeps audit trail).
    Archive {
        /// Task ID (supports `--id <ID>` or positional `<ID>`).
        #[clap(long)]
        id: Option<String>,
        /// Task ID positional fallback.
        #[clap(value_name = "ID")]
        id_positional: Option<String>,
        /// Require the task to be at this exact authoritative revision before archiving (#2126).
        #[clap(long)]
        expected_revision: Option<i64>,
    },
    /// Add a comment to a task (audit-only event).
    Comment {
        #[clap(long)]
        id: String,
        #[clap(long)]
        comment: String,
        /// Require the task to be at this exact authoritative revision before commenting (#2126).
        #[clap(long)]
        expected_revision: Option<i64>,
    },
    /// Edit a task's title, description, owner, or category.
    Edit {
        #[clap(long)]
        id: String,
        #[clap(long)]
        title: Option<String>,
        #[clap(long)]
        description: Option<String>,
        #[clap(long)]
        owner: Option<String>,
        #[clap(long)]
        category: Option<String>,
        /// Require the task to be at this exact authoritative revision before editing (#2126).
        #[clap(long)]
        expected_revision: Option<i64>,
    },
    /// Claim a task for active work (prevents other agents from interfering).
    Claim {
        #[clap(long)]
        id: String,
        /// Agent identifier (defaults to DECAPOD_AGENT_ID; 'unknown' is rejected).
        #[clap(long)]
        agent: Option<String>,
        /// Claim mode: exclusive takes assignment; shared joins as secondary owner.
        #[clap(long, value_enum, default_value = "exclusive")]
        mode: ClaimMode,
        /// Exclusive claim lease duration in seconds (default 1800, max 86400).
        #[clap(long)]
        lease_seconds: Option<u64>,
        /// Citable intent anchor (defaults to trajectory intent or intent:todo:<id>).
        #[clap(long)]
        intent_anchor: Option<String>,
    },
    /// Read claim status for a task (cache-first).
    ClaimStatus {
        #[clap(long)]
        id: String,
    },
    /// Project a TODO into the governed work-claim model.
    WorkClaim {
        #[clap(long)]
        id: String,
    },
    /// Renew an exclusive claim lease held by the current agent.
    Renew {
        #[clap(long)]
        id: String,
        /// Agent identifier (defaults to DECAPOD_AGENT_ID; 'unknown' is rejected).
        #[clap(long)]
        agent: Option<String>,
        /// Lease duration in seconds from now (default 1800, max 86400).
        #[clap(long)]
        lease_seconds: Option<u64>,
        /// Extend the active lease without rotating custody or shortening the deadline.
        #[clap(long)]
        heartbeat: bool,
    },
    /// Yield exclusive lease capacity without archiving the task (preserves generation history).
    Yield {
        #[clap(long)]
        id: String,
        /// Agent identifier (defaults to DECAPOD_AGENT_ID; 'unknown' is rejected).
        #[clap(long)]
        agent: Option<String>,
        /// Optional reason recorded on the yield event.
        #[clap(long, default_value = "")]
        reason: String,
    },
    /// Bounded fleet health projection: active leases, expired claims, path/scope overlaps.
    Fleet {
        /// Filter by agent id.
        #[clap(long)]
        agent: Option<String>,
    },
    /// Delegate narrower effective bounds and budget limits from a parent task.
    Delegate {
        #[clap(long)]
        parent: String,
        #[clap(long)]
        child: Option<String>,
        #[clap(long)]
        recipient: Option<String>,
        #[clap(long = "allow")]
        allow: Vec<String>,
        #[clap(long = "deny")]
        deny: Vec<String>,
        #[clap(long = "op")]
        ops: Vec<String>,
        #[clap(long)]
        resource: Option<String>,
        #[clap(long)]
        budget_total: Option<u64>,
        #[clap(long)]
        budget_child: Option<u64>,
        #[clap(long)]
        depth: Option<u32>,
    },
    /// Release a claimed task (makes it available for others).
    Release {
        #[clap(long)]
        id: String,
    },
    /// Rebuild / reconcile the todo projection from the canonical events table.
    Rebuild,
    /// Checkpoint, verify, or explicitly recover the task projection journal.
    Journal {
        #[clap(subcommand)]
        command: TodoJournalCommand,
    },
    /// Explicit task-scoped transfer between local datastores.
    Transfer {
        #[clap(subcommand)]
        command: TodoTransferCommand,
    },
    /// List available task categories.
    Categories,
    /// Register an agent and claim ownership of one or more categories.
    RegisterAgent {
        /// Agent identifier (defaults to environment or 'unknown').
        #[clap(long)]
        agent: Option<String>,
        #[clap(long = "category", required = true)]
        categories: Vec<String>,
    },
    /// List current category ownership claims.
    Ownerships {
        /// Filter by category.
        #[clap(long)]
        category: Option<String>,
        /// Filter by agent id.
        #[clap(long)]
        agent: Option<String>,
    },
    /// Record an agent heartbeat.
    Heartbeat {
        /// Agent identifier (defaults to environment or 'unknown').
        #[clap(long)]
        agent: Option<String>,
        /// Automatically claim eligible open tasks for this agent after heartbeat.
        #[clap(long, default_value_t = false)]
        autoclaim: bool,
        /// Maximum number of tasks to claim when --autoclaim is enabled.
        #[clap(long, default_value_t = 1)]
        max_claims: usize,
    },
    /// List agent presence records.
    Presence {
        /// Filter by agent id.
        #[clap(long)]
        agent: Option<String>,
    },
    /// Run the autonomous worker loop (heartbeat -> claim -> context -> execute -> lesson).
    WorkerRun {
        /// Agent identifier (defaults to environment or 'unknown').
        #[clap(long)]
        agent: Option<String>,
        /// Optional specific task id to execute first.
        #[clap(long)]
        task_id: Option<String>,
        /// Maximum tasks to claim and execute in this run.
        #[clap(long, default_value_t = 1)]
        max_tasks: usize,
        /// Persist lesson artifacts to knowledge + federation.
        #[clap(long, default_value_t = true)]
        lesson: bool,
        /// Archive tasks after completion.
        #[clap(long, default_value_t = false)]
        autoclose: bool,
    },
    /// Transfer a task between agents and record handoff artifacts.
    ///
    /// Houseboat lease graph: handoff advances generation, re-issues the
    /// exclusive lease to the receiver, and preserves the intent anchor.
    Handoff {
        #[clap(long)]
        id: String,
        #[clap(long)]
        to: String,
        #[clap(long)]
        /// Expected current owner; never changes the acting caller identity.
        from: Option<String>,
        #[clap(long)]
        summary: String,
        /// Exclusive lease duration for the receiving agent (seconds; default 30m, max 24h).
        #[clap(long)]
        lease_seconds: Option<u64>,
    },
    /// Add an additional owner to a task (supports multiple ownership).
    AddOwner {
        #[clap(long)]
        id: String,
        #[clap(long)]
        agent: String,
        /// Type of ownership claim: primary, secondary, watcher
        #[clap(long, default_value = "secondary")]
        claim_type: String,
    },
    /// Remove an owner from a task.
    RemoveOwner {
        #[clap(long)]
        id: String,
        #[clap(long)]
        agent: String,
    },
    /// List all owners of a task.
    ListOwners {
        #[clap(long)]
        id: String,
    },
    /// Register agent expertise level for a category.
    RegisterExpertise {
        #[clap(long)]
        agent: Option<String>,
        #[clap(long)]
        category: String,
        #[clap(long, default_value = "intermediate")]
        level: String,
    },
    /// List agent expertise claims.
    Expertise {
        #[clap(long)]
        agent: Option<String>,
        #[clap(long)]
        category: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Task {
    pub id: String,
    pub hash: String,
    pub title: String,
    pub description: String,
    pub tags: String,
    pub owner: String,
    pub due: Option<String>,
    pub r#ref: String,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub closed_at: Option<String>,
    pub dir_path: String,
    pub scope: String,
    pub parent_task_id: Option<String>,
    pub priority: String,
    pub depends_on: String,
    pub blocks: String,
    pub category: String,
    pub component: String,
    pub assigned_to: String,
    pub assigned_at: Option<String>,
    #[serde(default)]
    pub owners: Vec<TaskOwner>,
    #[serde(default)]
    pub comments: Vec<TaskComment>,
    pub one_shot: i32,
    /// Monotonic task revision used by compare-and-swap mutations.
    pub revision: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TaskOwner {
    pub agent_id: String,
    pub claim_type: String,
    pub claimed_at: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TaskComment {
    pub ts: String,
    pub actor: String,
    pub comment: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct TodoEvent {
    ts: String,
    event_id: String,
    event_type: String,
    #[serde(default = "default_todo_event_status")]
    status: String,
    task_id: Option<String>,
    payload: JsonValue,
    actor: String,
}

fn default_todo_event_status() -> String {
    "success".to_string()
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct CategoryOwnership {
    pub id: String,
    pub agent_id: String,
    pub category: String,
    pub claimed_at: String,
    pub updated_at: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AgentPresence {
    pub agent_id: String,
    pub last_seen: String,
    pub status: String,
    pub updated_at: String,
}

fn now_iso() -> String {
    crate::core::time::now_epoch_z()
}

fn parse_epoch_z(ts: &str) -> Option<u64> {
    ts.trim_end_matches('Z').parse::<u64>().ok()
}

fn now_unix_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn sanitize_branch_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '/' {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    out.trim_matches('/').to_string()
}

fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, error::DecapodError> {
    let mut current = Some(repo_root);
    let mut store_root = None;
    while let Some(path) = current {
        let candidate = path.join(".decapod").join("data");
        if candidate.exists() {
            store_root = Some(candidate);
            break;
        }
        current = path.parent();
    }
    let store_root = store_root.unwrap_or_else(|| repo_root.join(".decapod").join("data"));

    let capability = match args.first().copied().unwrap_or_default() {
        "status" | "branch" | "rev-parse" => ExternalCapability::VcsRead,
        _ => ExternalCapability::VcsWrite,
    };

    let output = external_action::execute(
        &store_root,
        capability,
        "todo.handoff.reconcile",
        "git",
        args,
        repo_root,
    )?;
    if !output.status.success() {
        return Err(error::DecapodError::ValidationError(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn reconcile_commit_to_agent_branch(
    repo_root: &Path,
    task_id: &str,
    target_agent: &str,
    summary: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let is_repo = run_git(repo_root, &["rev-parse", "--is-inside-work-tree"]);
    if is_repo.is_err() {
        return Ok(serde_json::json!({
            "status": "skipped",
            "reason": "not_a_git_repo"
        }));
    }

    let source_branch = run_git(repo_root, &["branch", "--show-current"])?;
    if source_branch.is_empty() {
        return Ok(serde_json::json!({
            "status": "skipped",
            "reason": "detached_head"
        }));
    }

    let target_branch = format!("{}/work", sanitize_branch_segment(target_agent));
    let status = run_git(repo_root, &["status", "--porcelain"])?;
    if status.trim().is_empty() {
        return Ok(serde_json::json!({
            "status": "skipped",
            "reason": "no_changes",
            "source_branch": source_branch,
            "target_branch": target_branch
        }));
    }

    run_git(repo_root, &["add", "-A"])?;
    let msg = format!("chore(reconcile): handoff {task_id} to {target_agent}");
    run_git(repo_root, &["commit", "-m", &msg])?;
    let commit = run_git(repo_root, &["rev-parse", "HEAD"])?;

    if source_branch == target_branch {
        return Ok(serde_json::json!({
            "status": "ok",
            "mode": "same_branch",
            "commit": commit,
            "source_branch": source_branch,
            "target_branch": target_branch
        }));
    }

    let target_exists = run_git(
        repo_root,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{target_branch}"),
        ],
    )
    .is_ok();

    if target_exists {
        run_git(repo_root, &["checkout", &target_branch])?;
        let cherry = run_git(repo_root, &["cherry-pick", &commit]);
        let _ = run_git(repo_root, &["checkout", &source_branch]);
        cherry?;
        Ok(serde_json::json!({
            "status": "ok",
            "mode": "cherry_pick",
            "commit": commit,
            "source_branch": source_branch,
            "target_branch": target_branch,
            "summary": summary
        }))
    } else {
        run_git(repo_root, &["checkout", "-b", &target_branch])?;
        let _ = run_git(repo_root, &["checkout", &source_branch]);
        Ok(serde_json::json!({
            "status": "ok",
            "mode": "created_branch",
            "commit": commit,
            "source_branch": source_branch,
            "target_branch": target_branch,
            "summary": summary
        }))
    }
}

pub fn todo_db_path(root: &Path) -> PathBuf {
    root.join(schemas::LOCAL_DB_NAME)
}

/// Active, unexpired todo lease reference used by workspace pruning safety gates (#2845).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveLeaseRef {
    pub task_id: String,
    pub hash: String,
    pub assigned_to: String,
    pub dir_path: String,
    pub lease_expires_at: Option<String>,
}

/// Return all open/in-progress tasks holding an active, unexpired exclusive lease.
///
/// Legacy assigned tasks with no `lease_expires_at` (`LeaseState::Unspecified`) are
/// treated fail-closed as active leases. Tasks whose lease timestamp is in the past
/// (`LeaseState::Expired`) or whose lifecycle is `yielded`/`expired`/`released` are
/// excluded.
pub fn list_active_unexpired_lease_refs(
    root: &Path,
) -> Result<Vec<ActiveLeaseRef>, error::DecapodError> {
    let now_ts = now_iso();
    if crate::core::state_runtime::is_memoria_backed_store_root(root) {
        let sidecar = match crate::core::state_runtime::open_memoria_state_for_store(root) {
            Ok(repo) => repo,
            Err(error::DecapodError::NotFound(_)) => return Ok(vec![]),
            Err(err) => return Err(err),
        };
        let (_, active) = sidecar.local_only().load_active_frontier_snapshot()?;
        let mut out = Vec::new();
        for task in active {
            let Some(assigned_to) = task.assigned_to.filter(|a| !a.trim().is_empty()) else {
                continue;
            };
            if matches!(task.status.as_str(), "done" | "archived") {
                continue;
            }
            let lease_expires_at = task.lease_expires_at.map(|secs| format!("{secs}Z"));
            if matches!(
                fleet_coord::lease_state(lease_expires_at.as_deref(), &now_ts),
                fleet_coord::LeaseState::Expired
            ) {
                continue;
            }
            out.push(ActiveLeaseRef {
                task_id: task.id,
                hash: task.hash,
                assigned_to,
                dir_path: task.dir_path,
                lease_expires_at,
            });
        }
        return Ok(out);
    }

    let db_path = todo_db_path(root);
    if !db_path.is_file() {
        return Ok(vec![]);
    }
    let conn = connect_todo(root)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, COALESCE(hash, ''), COALESCE(assigned_to, ''), COALESCE(dir_path, ''),
                    lease_expires_at, COALESCE(lease_lifecycle, '')
             FROM tasks
             WHERE status NOT IN ('done', 'archived')
               AND assigned_to IS NOT NULL AND assigned_to != ''",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
            ))
        })
        .map_err(error::DecapodError::StorageError)?;

    let mut out = Vec::new();
    for row in rows {
        let (task_id, hash, assigned_to, dir_path, lease_expires_at, lifecycle_raw) =
            row.map_err(error::DecapodError::StorageError)?;
        if matches!(
            lifecycle_raw.trim().to_ascii_lowercase().as_str(),
            "yielded" | "expired" | "released"
        ) {
            continue;
        }
        if matches!(
            fleet_coord::lease_state(lease_expires_at.as_deref(), &now_ts),
            fleet_coord::LeaseState::Expired
        ) {
            continue;
        }
        out.push(ActiveLeaseRef {
            task_id,
            hash,
            assigned_to,
            dir_path,
            lease_expires_at,
        });
    }
    Ok(out)
}

fn connect_todo(root: &Path) -> Result<Connection, error::DecapodError> {
    let db_path = todo_db_path(root);
    crate::db::db_connect(&db_path.to_string_lossy())
}

fn ensure_schema(conn: &Connection) -> Result<(), error::DecapodError> {
    // Read operations are intentionally backed by Dactyl read-only
    // connections. Schema creation, additive migrations, and invariant
    // repairs belong to the write-side initialization path; attempting them
    // here turns an otherwise valid read into a ReadOnly storage failure.
    // A missing or incompatible schema still fails at the actual query and
    // is repaired by the next governed initialization/migration step.
    crate::core::storage_compaction::check_read_compatibility(conn)?;
    if conn.is_read_only() {
        return Ok(());
    }

    guard_task_schema_initialization(conn)?;
    conn.execute(schemas::TODO_DB_SCHEMA_META, [])?;
    crate::core::storage_compaction::check_storage_format_compatibility(conn)?;
    crate::core::events::ensure_tables(conn)?;

    let current: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE namespace = ?1 AND key = 'schema_version'",
            [schemas::TODO_META_NAMESPACE],
            |row| row.get(0),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;

    let current_version: u32 = current
        .as_deref()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);

    // Always enforce critical additive tables/indexes even when schema_version is current.
    // Cached CI databases can carry stale meta while missing newer tables.
    // Consolidated agents surface (#1129) replaces agent_presence/trust/expertise/category_claims.
    conn.execute(schemas::TODO_DB_SCHEMA_TASKS, [])?;
    conn.execute_batch(schemas::AGENTS_TABLE_SCHEMA)
        .map_err(error::DecapodError::StorageError)?;
    // Task tags junction (#1130); denormalized tasks.tags kept for one-release compat.
    conn.execute_batch(schemas::TODO_DB_SCHEMA_TASK_TAGS)
        .map_err(error::DecapodError::StorageError)?;
    conn.execute(schemas::TODO_DB_SCHEMA_TASK_OWNERS, [])?;
    // Preserve the first historical claim for each pair before installing the
    // invariant required by concurrent owner upserts.
    conn.execute(
        "DELETE FROM task_owners
         WHERE rowid NOT IN (
             SELECT MIN(rowid) FROM task_owners GROUP BY task_id, agent_id
         )",
        [],
    )?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_TASK_OWNERS_UNIQUE, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_TASK_DEPENDENCIES, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_TASK_DEPS_DEPENDS_ON, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_RISK_ZONES, [])?;
    conn.execute(schemas::POLICY_DB_SCHEMA_APPROVALS, [])?;
    conn.execute(schemas::POLICY_DB_SCHEMA_INDEX, [])?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS authoring_bindings (
        worktree_id TEXT PRIMARY KEY, task_id TEXT NOT NULL, agent_id TEXT NOT NULL,
        lease_generation INTEGER NOT NULL, branch TEXT NOT NULL,
        repository_id TEXT NOT NULL, updated_at TEXT NOT NULL,
        ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed',
        external_ref TEXT);
        DELETE FROM authoring_bindings
        WHERE rowid NOT IN (
            SELECT MAX(rowid) FROM authoring_bindings GROUP BY task_id
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_authoring_bindings_task_id
        ON authoring_bindings(task_id);",
    )?;
    // Idempotent column migrations for existing authoring_bindings schemas (#2215).
    let _ = conn.execute(
        "ALTER TABLE authoring_bindings ADD COLUMN ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed'",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE authoring_bindings ADD COLUMN external_ref TEXT",
        [],
    );
    conn.execute_batch(schemas::STORAGE_COMPONENTS_SCHEMA)
        .map_err(error::DecapodError::StorageError)?;
    conn.execute_batch(schemas::STORAGE_COMPONENT_REFS_SCHEMA)
        .map_err(error::DecapodError::StorageError)?;
    conn.execute_batch(schemas::STORAGE_MIGRATION_MANIFESTS_SCHEMA)
        .map_err(error::DecapodError::StorageError)?;
    seed_default_risk_zones(conn)?;
    // Houseboat 2 lease columns must exist even if meta was advanced without the ALTER.
    let _ = conn.execute("ALTER TABLE tasks ADD COLUMN lease_expires_at TEXT", []);
    let _ = conn.execute(
        "ALTER TABLE tasks ADD COLUMN lease_generation INTEGER DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE tasks ADD COLUMN lease_lifecycle TEXT DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE tasks ADD COLUMN intent_anchor TEXT DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE tasks ADD COLUMN revision INTEGER NOT NULL DEFAULT 0",
        [],
    );
    crate::core::storage_contracts::ensure_sqlite_write_boundary_triggers(conn)?;
    if current_version >= schemas::TODO_SCHEMA_VERSION {
        return Ok(());
    }

    conn.execute(schemas::TODO_DB_SCHEMA_TASKS, [])?;
    // task_events removed (#1127); unified events table is created by events::ensure_tables.
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_STATUS, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_SCOPE, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_DIR, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_TASK_VERIFICATION, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_VERIFICATION_STATUS, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_TASK_DEPENDENCIES, [])?;
    conn.execute(schemas::TODO_DB_SCHEMA_INDEX_TASK_DEPS_DEPENDS_ON, [])?;

    if current_version < 2 {
        conn.execute(schemas::TODO_DB_SCHEMA_CATEGORIES, [])?;
        seed_default_categories(conn)?;
    }

    if current_version < 3 {
        let _ = conn.execute("ALTER TABLE tasks ADD COLUMN category TEXT DEFAULT ''", []);
        migrate_task_categories(conn)?;
    }

    if current_version < 4 {
        let _ = conn.execute("ALTER TABLE tasks ADD COLUMN component TEXT DEFAULT ''", []);
        migrate_task_components(conn)?;
    }

    if current_version < 5 {
        let _ = conn.execute(
            "ALTER TABLE tasks ADD COLUMN description TEXT DEFAULT ''",
            [],
        );
    }

    if current_version < 6 {
        conn.execute(schemas::TODO_DB_SCHEMA_TASK_VERIFICATION, [])?;
        conn.execute(schemas::TODO_DB_SCHEMA_INDEX_VERIFICATION_STATUS, [])?;
    }

    if current_version < 7 {
        let _ = conn.execute(
            "ALTER TABLE tasks ADD COLUMN assigned_to TEXT DEFAULT ''",
            [],
        );
        let _ = conn.execute("ALTER TABLE tasks ADD COLUMN assigned_at TEXT", []);
    }

    if current_version < 8 {
        // Category ownership now lives in agents.category_claims_json (#1129).
        migrate_existing_category_ownerships(conn)?;
    }

    if current_version < 9 {
        // agent_presence folded into agents (#1129); table is ensured above.
    }

    if current_version < 10 {
        // Multiple owners support (also always-enforced above).
        conn.execute(schemas::TODO_DB_SCHEMA_TASK_OWNERS, [])?;
        // Agent expertise folded into agents.expertise_json (#1129).
    }

    if current_version < 11 {
        // Agent trust tiers folded into agents.trust_level (#1129).
    }

    if current_version < 12 {
        // Operational risk zones
        conn.execute(schemas::TODO_DB_SCHEMA_RISK_ZONES, [])?;
    }

    if current_version < 13 {
        conn.execute(schemas::TODO_DB_SCHEMA_TASK_DEPENDENCIES, [])?;
        conn.execute(schemas::TODO_DB_SCHEMA_INDEX_TASK_DEPS_DEPENDS_ON, [])?;
        backfill_task_dependencies(conn)?;
    }

    if current_version < 14 {
        let _ = conn.execute("ALTER TABLE tasks ADD COLUMN hash TEXT DEFAULT ''", []);
        conn.execute(
            "UPDATE tasks
             SET hash = lower(
                CASE
                    WHEN instr(id, '_') > 0 THEN substr(id, instr(id, '_') + 1, 6)
                    ELSE substr(id, 1, 6)
                END
             )
             WHERE hash = '' OR hash IS NULL",
            [],
        )?;
        conn.execute(schemas::TODO_DB_SCHEMA_INDEX_HASH, [])?;
    }

    if current_version < 16 {
        // Houseboat 2: exclusive claim leases for fleet coordination.
        let _ = conn.execute("ALTER TABLE tasks ADD COLUMN lease_expires_at TEXT", []);
    }

    if current_version < 17 {
        // Houseboat 2 wave 2: lease graph generation, lifecycle, intent anchor.
        let _ = conn.execute(
            "ALTER TABLE tasks ADD COLUMN lease_generation INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE tasks ADD COLUMN lease_lifecycle TEXT DEFAULT ''",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE tasks ADD COLUMN intent_anchor TEXT DEFAULT ''",
            [],
        );
    }
    conn.execute(
        "INSERT INTO meta(namespace, key, value) VALUES(?1, 'schema_version', ?2)
         ON CONFLICT(namespace, key) DO UPDATE SET value=excluded.value",
        crate::core::db::params![
            schemas::TODO_META_NAMESPACE,
            schemas::TODO_SCHEMA_VERSION.to_string()
        ],
    )?;
    if current_version == 0 {
        crate::core::storage_compaction::stamp_storage_format_metadata(conn)?;
    }
    crate::core::storage_contracts::ensure_sqlite_write_boundary_triggers(conn)?;

    Ok(())
}

fn seed_default_risk_zones(conn: &Connection) -> Result<(), error::DecapodError> {
    let ts = now_iso();
    let zones = vec![
        (
            "todo.claim.exclusive",
            "Exclusive claims require basic trust",
            "basic",
            0,
        ),
        (
            "todo.claim.shared",
            "Shared claims require verified trust",
            "verified",
            0,
        ),
        (
            "todo.handoff",
            "Task handoff requires verified trust and explicit approval",
            "verified",
            1,
        ),
        (
            "federation.mutate",
            "Knowledge graph mutations require verified trust",
            "verified",
            0,
        ),
        (
            "decisioning.mutate",
            "Decision capture requires basic trust",
            "basic",
            0,
        ),
        (
            "aptitude.mutate",
            "Aptitude preference mutations require basic trust",
            "basic",
            0,
        ),
        (
            "workspace.authoring",
            "Workspace checkout authoring bindings require basic trust",
            "basic",
            0,
        ),
        (
            "policy.control",
            "Policy mutations require core trust and explicit approval",
            "core",
            1,
        ),
        (
            "control.mutate",
            "Fallback mutation zone for unclassified mutators",
            "basic",
            0,
        ),
    ];

    for (zone_name, description, required_trust_level, requires_approval) in zones {
        conn.execute(
            "INSERT OR IGNORE INTO risk_zones(id, zone_name, description, required_trust_level, requires_approval, created_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            crate::core::db::params![
                crate::core::ulid::new_ulid(),
                zone_name,
                description,
                required_trust_level,
                requires_approval,
                ts
            ],
        )
        .map_err(error::DecapodError::StorageError)?;
    }

    Ok(())
}

fn seed_default_categories(conn: &Connection) -> Result<(), error::DecapodError> {
    let categories = vec![
        (
            "features",
            "New features and enhancements",
            "feature,add,implement,create new",
        ),
        (
            "bugs",
            "Bug fixes and corrections",
            "fix,bug,issue,error,broken",
        ),
        (
            "docs",
            "Documentation updates",
            "docs,documentation,readme,comment",
        ),
        (
            "ci",
            "CI/CD and automation",
            "ci,github actions,workflow,pipeline,deploy",
        ),
        (
            "refactor",
            "Code refactoring",
            "refactor,restructure,cleanup,improve",
        ),
        (
            "tests",
            "Test coverage and quality",
            "test,spec,coverage,unit,integration",
        ),
        (
            "security",
            "Security improvements",
            "security,auth,permission,vulnerability",
        ),
        (
            "performance",
            "Performance optimizations",
            "perf,performance,speed,optimize",
        ),
        (
            "backend",
            "Backend development",
            "backend,server,api,database",
        ),
        (
            "frontend",
            "Frontend development",
            "frontend,ui,web,css,jsx",
        ),
        ("api", "API design and changes", "api,endpoint,rest,graphql"),
        (
            "database",
            "Database schema and queries",
            "db,database,schema,migration,sql",
        ),
        (
            "infra",
            "Infrastructure and DevOps",
            "infra,docker,kubernetes,cloud",
        ),
        (
            "tooling",
            "Tooling and developer experience",
            "tool,cli,devx,script",
        ),
        ("ux", "User experience and design", "ux,design,ui,usability"),
    ];

    let ts = now_iso();
    for (name, desc, keywords) in categories {
        conn.execute(
            "INSERT OR IGNORE INTO categories(id, name, description, keywords, created_at)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            crate::core::db::params![crate::core::ulid::new_ulid(), name, desc, keywords, ts],
        )?;
    }
    Ok(())
}

fn migrate_task_categories(conn: &Connection) -> Result<(), error::DecapodError> {
    let mut stmt =
        conn.prepare("SELECT id, title, tags FROM tasks WHERE category = '' OR category IS NULL")?;
    let tasks: Vec<(String, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .filter_map(|r| r.ok())
        .collect();

    for (id, title, tags) in tasks {
        if let Some(cat) = infer_category(&title, &tags) {
            conn.execute(
                "UPDATE tasks SET category = ?1 WHERE id = ?2",
                crate::core::db::params![cat, id],
            )?;
        }
    }
    Ok(())
}

fn migrate_existing_category_ownerships(conn: &Connection) -> Result<(), error::DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT category, assigned_to, MIN(COALESCE(assigned_at, created_at)) AS claimed_at
             FROM tasks
             WHERE category != '' AND assigned_to != '' AND status NOT IN ('done', 'archived')
             GROUP BY category, assigned_to
             ORDER BY claimed_at ASC",
        )
        .map_err(error::DecapodError::StorageError)?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(error::DecapodError::StorageError)?;

    for row in rows {
        let (category, agent_id, claimed_at) = row.map_err(error::DecapodError::StorageError)?;
        // Only claim if no owner yet (preserves first-claim-wins from unique category).
        if get_category_owner(conn, &category)?.is_none() {
            claim_category_for_agent(conn, &agent_id, &category, &claimed_at)?;
        }
    }

    Ok(())
}

fn migrate_task_components(conn: &Connection) -> Result<(), error::DecapodError> {
    let mut stmt = conn
        .prepare("SELECT id, title, tags FROM tasks WHERE component = '' OR component IS NULL")?;
    let tasks: Vec<(String, String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .filter_map(|r| r.ok())
        .collect();

    for (id, title, tags) in tasks {
        if let Some(comp) = infer_component(&title, &tags) {
            conn.execute(
                "UPDATE tasks SET component = ?1 WHERE id = ?2",
                crate::core::db::params![comp, id],
            )?;
        }
    }
    Ok(())
}

pub fn infer_component(title: &str, tags: &str) -> Option<String> {
    let text = format!("{title} {tags}").to_lowercase();

    let component_keywords = vec![
        ("main", vec!["main", "binary", "cli", "command"]),
        ("lib", vec!["library", "lib", "core", "module"]),
        (
            "actions",
            vec!["github action", "workflow", "ci", "pipeline", "caching"],
        ),
        (
            "aptitude",
            vec!["aptitude", "preference", "pattern", "observation"],
        ),
        ("todo", vec!["todo", "task", "work tracking"]),
        ("security", vec!["security", "credential", "key", "auth"]),
        ("intent", vec!["intent", "methodology", "contract"]),
        ("architecture", vec!["architecture", "system design"]),
        ("docs", vec!["docs", "documentation", "readme"]),
        ("templates", vec!["template", "scaffold", "constitution"]),
        ("mise", vec!["mise", "tooling", "version manager"]),
        ("policy", vec!["policy", "risk", "approval"]),
        ("health", vec!["health", "proof", "validate"]),
        ("cron", vec!["cron", "schedule", "automation"]),
        ("reflex", vec!["reflex", "trigger", "hook"]),
    ];

    for (component, keywords) in component_keywords {
        for keyword in keywords {
            if text.contains(keyword) {
                return Some(component.to_string());
            }
        }
    }
    None
}

pub fn infer_category(title: &str, tags: &str) -> Option<String> {
    let text = format!("{title} {tags}").to_lowercase();

    let category_keywords = vec![
        (
            "features",
            vec!["feature", "add", "implement", "create new", "new"],
        ),
        (
            "bugs",
            vec!["fix", "bug", "issue", "error", "broken", "repair"],
        ),
        (
            "docs",
            vec!["docs", "documentation", "readme", "comment", "doc"],
        ),
        (
            "ci",
            vec![
                "ci",
                "github action",
                "workflow",
                "pipeline",
                "deploy",
                "github",
            ],
        ),
        (
            "refactor",
            vec!["refactor", "restructure", "cleanup", "improve", "clean"],
        ),
        (
            "tests",
            vec!["test", "spec", "coverage", "unit", "integration", "testing"],
        ),
        (
            "security",
            vec!["security", "auth", "permission", "vulnerability", "secure"],
        ),
        (
            "performance",
            vec!["perf", "performance", "speed", "optimize", "fast"],
        ),
        ("backend", vec!["backend", "server", "database", "db"]),
        (
            "frontend",
            vec!["frontend", "ui", "web", "css", "jsx", "html"],
        ),
        ("api", vec!["api", "endpoint", "rest", "graphql"]),
        (
            "database",
            vec!["database", "db", "schema", "migration", "sql"],
        ),
        (
            "infra",
            vec!["infra", "docker", "kubernetes", "cloud", "aws", "gcp"],
        ),
        ("tooling", vec!["tool", "cli", "devx", "script", "utility"]),
        ("ux", vec!["ux", "design", "usability", "user"]),
    ];

    for (category, keywords) in category_keywords {
        for keyword in keywords {
            if text.contains(keyword) {
                return Some(category.to_string());
            }
        }
    }
    None
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub description: String,
    pub keywords: String,
    pub created_at: String,
}

pub fn list_categories(root: &Path) -> Result<Vec<Category>, error::DecapodError> {
    if crate::core::state_runtime::is_memoria_backed_store_root(root) {
        return Ok(todo_state::default_state_categories());
    }
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.categories", |conn| {
        ensure_schema(conn)?;
        let mut stmt = conn.prepare(
            "SELECT id, name, description, keywords, created_at FROM categories ORDER BY name",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Category {
                id: row.get(0)?,
                name: row.get(1)?,
                description: row.get(2)?,
                keywords: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        let mut categories = Vec::new();
        for r in rows {
            categories.push(r?);
        }
        Ok(categories)
    })
}

fn register_agent_categories(
    root: &Path,
    agent_id: &str,
    categories: &[String],
) -> Result<serde_json::Value, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let ts = now_iso();

    let normalized: Vec<String> = categories
        .iter()
        .flat_map(|c| c.split(','))
        .map(|c| c.trim().to_lowercase())
        .filter(|c| !c.is_empty())
        .collect();

    if normalized.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "At least one non-empty category is required".into(),
        ));
    }

    broker.with_transaction(&db_path, "decapod", None, "todo.register_agent", |conn| {
        ensure_schema(conn)?;
        touch_agent_presence(conn, agent_id, &ts)?;

        for category in &normalized {
            let exists: Option<String> = conn
                .query_row(
                    "SELECT name FROM categories WHERE name = ?",
                    [category],
                    |row| row.get(0),
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            if exists.is_none() {
                return Err(error::DecapodError::ValidationError(format!(
                    "Unknown category '{category}' (run `decapod todo categories`)"
                )));
            }

            claim_category_for_agent(conn, agent_id, category, &ts)?;
        }

        Ok(())
    })?;

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.register_agent",
        "status": "ok",
        "root": root.to_string_lossy(),
        "agent_id": agent_id,
        "categories": normalized,
    }))
}

fn list_category_ownerships(
    root: &Path,
    category: Option<&str>,
    agent: Option<&str>,
) -> Result<Vec<CategoryOwnership>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.ownerships", |conn| {
        ensure_schema(conn)?;
        let mut agent_ids: Vec<String> = Vec::new();
        if let Some(a) = agent {
            agent_ids.push(a.to_string());
        } else {
            let mut stmt = conn
                .prepare("SELECT agent_id FROM agents ORDER BY agent_id")
                .map_err(error::DecapodError::StorageError)?;
            agent_ids = stmt
                .query_map([], |row| row.get(0))
                .map_err(error::DecapodError::StorageError)?
                .filter_map(|r| r.ok())
                .collect();
        }

        let category_filter = category.map(|c| c.to_lowercase());
        let mut out = Vec::new();
        for agent_id in agent_ids {
            let claims = load_agent_category_claims(conn, &agent_id)?;
            for claim in claims {
                if category_filter
                    .as_ref()
                    .is_some_and(|c| claim.category != *c)
                {
                    continue;
                }
                out.push(CategoryOwnership {
                    id: claim.id,
                    agent_id: agent_id.clone(),
                    category: claim.category,
                    claimed_at: claim.claimed_at,
                    updated_at: claim.updated_at,
                });
            }
        }
        out.sort_by(|a, b| a.category.cmp(&b.category));
        Ok(out)
    })
}

// --- Agents table helpers (#1129) -------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentExpertiseEntry {
    id: String,
    category: String,
    level: String,
    claimed_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentCategoryClaimEntry {
    id: String,
    category: String,
    claimed_at: String,
    updated_at: String,
}

fn ensure_agent_row(
    conn: &Connection,
    agent_id: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    conn.execute(
        "INSERT INTO agents(agent_id, last_seen, status, updated_at, trust_level, expertise_json, category_claims_json)
         VALUES(?1, ?2, 'active', ?3, 'basic', '[]', '[]')
         ON CONFLICT(agent_id) DO NOTHING",
        crate::core::db::params![agent_id, ts, ts],
    )
    .map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn touch_agent_presence(
    conn: &Connection,
    agent_id: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    conn.execute(
        "INSERT INTO agents(agent_id, last_seen, status, updated_at, trust_level, expertise_json, category_claims_json)
         VALUES(?1, ?2, 'active', ?3, 'basic', '[]', '[]')
         ON CONFLICT(agent_id) DO UPDATE SET
           last_seen = excluded.last_seen,
           status = 'active',
           updated_at = excluded.updated_at",
        crate::core::db::params![agent_id, ts, ts],
    )
    .map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn load_agent_json_array(
    conn: &Connection,
    agent_id: &str,
    column: &str,
) -> Result<JsonValue, error::DecapodError> {
    let sql = format!("SELECT {column} FROM agents WHERE agent_id = ?1");
    let raw: Option<String> = conn
        .query_row(&sql, [agent_id], |row| row.get(0))
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    let Some(raw) = raw else {
        return Ok(JsonValue::Array(vec![]));
    };
    Ok(serde_json::from_str(&raw).unwrap_or_else(|_| JsonValue::Array(vec![])))
}

fn save_agent_json_array(
    conn: &Connection,
    agent_id: &str,
    column: &str,
    value: &JsonValue,
    ts: &str,
) -> Result<(), error::DecapodError> {
    ensure_agent_row(conn, agent_id, ts)?;
    let sql = format!("UPDATE agents SET {column} = ?1, updated_at = ?2 WHERE agent_id = ?3");
    conn.execute(
        &sql,
        crate::core::db::params![
            serde_json::to_string(value).unwrap_or_else(|_| "[]".into()),
            ts,
            agent_id
        ],
    )
    .map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn load_agent_category_claims(
    conn: &Connection,
    agent_id: &str,
) -> Result<Vec<AgentCategoryClaimEntry>, error::DecapodError> {
    let arr = load_agent_json_array(conn, agent_id, "category_claims_json")?;
    Ok(serde_json::from_value(arr).unwrap_or_default())
}

fn save_agent_category_claims(
    conn: &Connection,
    agent_id: &str,
    claims: &[AgentCategoryClaimEntry],
    ts: &str,
) -> Result<(), error::DecapodError> {
    let value = serde_json::to_value(claims).unwrap_or_else(|_| JsonValue::Array(vec![]));
    save_agent_json_array(conn, agent_id, "category_claims_json", &value, ts)
}

fn load_agent_expertise_entries(
    conn: &Connection,
    agent_id: &str,
) -> Result<Vec<AgentExpertiseEntry>, error::DecapodError> {
    let arr = load_agent_json_array(conn, agent_id, "expertise_json")?;
    Ok(serde_json::from_value(arr).unwrap_or_default())
}

fn save_agent_expertise_entries(
    conn: &Connection,
    agent_id: &str,
    entries: &[AgentExpertiseEntry],
    ts: &str,
) -> Result<(), error::DecapodError> {
    let value = serde_json::to_value(entries).unwrap_or_else(|_| JsonValue::Array(vec![]));
    save_agent_json_array(conn, agent_id, "expertise_json", &value, ts)
}

/// Force-claim a category for an agent (removes the claim from any prior owner).
fn claim_category_for_agent(
    conn: &Connection,
    agent_id: &str,
    category: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    if category.is_empty() || agent_id.is_empty() {
        return Ok(());
    }
    // Remove category from any existing owner.
    let mut stmt = conn
        .prepare("SELECT agent_id FROM agents")
        .map_err(error::DecapodError::StorageError)?;
    let agent_ids: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .map_err(error::DecapodError::StorageError)?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    for other_id in agent_ids {
        let mut claims = load_agent_category_claims(conn, &other_id)?;
        let before = claims.len();
        claims.retain(|c| c.category != category);
        if claims.len() != before {
            save_agent_category_claims(conn, &other_id, &claims, ts)?;
        }
    }
    // Upsert onto target agent.
    ensure_agent_row(conn, agent_id, ts)?;
    let mut claims = load_agent_category_claims(conn, agent_id)?;
    if let Some(existing) = claims.iter_mut().find(|c| c.category == category) {
        existing.claimed_at = ts.to_string();
        existing.updated_at = ts.to_string();
    } else {
        claims.push(AgentCategoryClaimEntry {
            id: crate::core::ulid::new_ulid(),
            category: category.to_string(),
            claimed_at: ts.to_string(),
            updated_at: ts.to_string(),
        });
    }
    save_agent_category_claims(conn, agent_id, &claims, ts)
}

fn clear_agent_category_claims(
    conn: &Connection,
    agent_id: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    save_agent_category_claims(conn, agent_id, &[], ts)
}

// --- Task tags helpers (#1130) ----------------------------------------------

fn parse_tags_csv(tags: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for tag in tags.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if seen.insert(tag.to_string()) {
            out.push(tag.to_string());
        }
    }
    out
}

/// Dual-write tags into the task_tags junction while keeping tasks.tags string.
fn sync_task_tags(
    conn: &Connection,
    task_id: &str,
    tags_csv: &str,
) -> Result<(), error::DecapodError> {
    conn.execute(
        "DELETE FROM task_tags WHERE task_id = ?1",
        crate::core::db::params![task_id],
    )
    .map_err(error::DecapodError::StorageError)?;
    for tag in parse_tags_csv(tags_csv) {
        conn.execute(
            "INSERT OR IGNORE INTO task_tags(task_id, tag) VALUES(?1, ?2)",
            crate::core::db::params![task_id, tag],
        )
        .map_err(error::DecapodError::StorageError)?;
    }
    Ok(())
}

/// Prefer junction rows when present; fall back to denormalized tasks.tags.
fn load_task_tags(
    conn: &Connection,
    task_id: &str,
    fallback: &str,
) -> Result<String, error::DecapodError> {
    let mut stmt = conn
        .prepare("SELECT tag FROM task_tags WHERE task_id = ?1 ORDER BY tag")
        .map_err(error::DecapodError::StorageError)?;
    let tags: Vec<String> = stmt
        .query_map([task_id], |row| row.get(0))
        .map_err(error::DecapodError::StorageError)?
        .filter_map(|r| r.ok())
        .collect();
    if tags.is_empty() {
        Ok(fallback.to_string())
    } else {
        Ok(tags.join(","))
    }
}

fn is_agent_stale(
    conn: &Connection,
    agent_id: &str,
    now_ts: &str,
    timeout_secs: u64,
) -> Result<bool, error::DecapodError> {
    let last_seen: Option<String> = conn
        .query_row(
            "SELECT last_seen FROM agents WHERE agent_id = ?",
            [agent_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    let Some(last_seen) = last_seen else {
        return Ok(true);
    };

    let Some(now) = parse_epoch_z(now_ts) else {
        return Ok(false);
    };
    let Some(seen) = parse_epoch_z(&last_seen) else {
        return Ok(true);
    };
    Ok(now.saturating_sub(seen) > timeout_secs)
}

fn record_heartbeat(root: &Path, agent_id: &str) -> Result<serde_json::Value, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let ts = now_iso();
    broker.with_transaction(&db_path, "decapod", None, "todo.heartbeat", |conn| {
        ensure_schema(conn)?;
        touch_agent_presence(conn, agent_id, &ts)?;

        let ev = TodoEvent {
            ts: ts.clone(),
            event_id: crate::core::ulid::new_ulid(),
            event_type: "agent.heartbeat".to_string(),
            status: "success".to_string(),
            task_id: None,
            payload: serde_json::json!({ "agent_id": agent_id }),
            actor: agent_id.to_string(),
        };
        append_event(conn, &ev)?;
        insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
        Ok(())
    })?;

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.heartbeat",
        "status": "ok",
        "root": root.to_string_lossy(),
        "agent_id": agent_id,
    }))
}

pub fn clock_in_agent_presence(store: &Store) -> Result<(), error::DecapodError> {
    let default_agent = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
    if let Some(sidecar) = todo_state::state_runtime(&store.root)? {
        if !authoring::is_missing_or_unknown_actor(&default_agent) {
            let _ = sidecar.record_presence(&default_agent, "active", now_unix_secs())?;
        }
        return Ok(());
    }
    let _ = record_heartbeat(&store.root, &default_agent)?;
    Ok(())
}

pub fn cleanup_stale_agent_assignments(
    root: &Path,
    stale_agents: &[String],
    reason: &str,
) -> Result<usize, error::DecapodError> {
    cleanup_session_assignments(root, stale_agents, reason, None)
}

pub(crate) fn cleanup_expired_checkout_assignments(
    root: &Path,
    stale_agents: &[String],
    checkout: &crate::core::workspace::CheckoutIdentity,
) -> Result<usize, error::DecapodError> {
    cleanup_session_assignments(root, stale_agents, "session.expired", Some(checkout))
}

fn checkout_session_task(
    conn: &Connection,
    checkout: &crate::core::workspace::CheckoutIdentity,
) -> Result<Option<(String, String)>, error::DecapodError> {
    Ok(conn
        .query_row(
            "SELECT t.id, t.assigned_to FROM tasks t
             JOIN authoring_bindings b ON b.task_id = t.id
             WHERE b.worktree_id = ?1
               AND b.repository_id = ?2
               AND b.agent_id = t.assigned_to
               AND b.lease_generation = t.lease_generation
               AND t.status NOT IN ('done', 'archived')",
            crate::core::db::params![
                checkout.worktree_id.as_str(),
                checkout.repository_id.as_str()
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

fn cleanup_session_assignments(
    root: &Path,
    stale_agents: &[String],
    reason: &str,
    checkout: Option<&crate::core::workspace::CheckoutIdentity>,
) -> Result<usize, error::DecapodError> {
    if stale_agents.is_empty() {
        return Ok(0);
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::cleanup_session_assignments_state(&sidecar, root, stale_agents, reason);
    }

    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let ts = now_iso();
    let lifecycle = if reason == "session.expired" {
        LeaseLifecycle::Expired
    } else {
        LeaseLifecycle::Released
    };
    let selection = match checkout {
        Some(checkout) => TaskJournalSelection::CheckoutOwnedBy {
            actors: stale_agents.to_vec(),
            checkout: checkout.clone(),
        },
        None => TaskJournalSelection::OwnedBy(stale_agents.to_vec()),
    };

    with_task_journal(
        &broker,
        &db_path,
        "decapod",
        None,
        "todo.session.cleanup",
        selection,
        |conn| {
            ensure_schema(conn)?;
            let mut released_count = 0usize;
            let bound_task = checkout
                .map(|identity| checkout_session_task(conn, identity))
                .transpose()?
                .flatten();

            for agent_id in stale_agents {
                let mut task_ids = Vec::new();
                if checkout.is_some() {
                    if let Some((id, owner)) = &bound_task
                        && owner == agent_id
                    {
                        task_ids.push(id.clone());
                    }
                } else {
                    let mut stmt = conn
                        .prepare(
                            "SELECT id FROM tasks
                             WHERE assigned_to = ?1
                               AND status NOT IN ('done', 'archived')",
                        )
                        .map_err(error::DecapodError::StorageError)?;
                    let rows = stmt
                        .query_map(crate::core::db::params![agent_id], |row| {
                            row.get::<_, String>(0)
                        })
                        .map_err(error::DecapodError::StorageError)?;
                    for row in rows {
                        task_ids.push(row.map_err(error::DecapodError::StorageError)?);
                    }
                }

                for task_id in task_ids {
                    let changed = conn
                        .execute(
                            "UPDATE tasks
                             SET assigned_to = '', assigned_at = NULL, lease_expires_at = NULL,
                                 lease_lifecycle = ?1, updated_at = ?2, revision = revision + 1
                             WHERE id = ?3
                               AND assigned_to = ?4
                               AND status NOT IN ('done', 'archived')",
                            crate::core::db::params![lifecycle.as_str(), ts, task_id, agent_id],
                        )
                        .map_err(error::DecapodError::StorageError)?;
                    if changed > 0 {
                        conn.execute(
                            "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                            crate::core::db::params![task_id, agent_id],
                        )
                        .map_err(error::DecapodError::StorageError)?;
                        sync_legacy_owner_column(conn, &task_id)?;
                        released_count += changed;

                        let ev = TodoEvent {
                            ts: ts.clone(),
                            event_id: crate::core::ulid::new_ulid(),
                            event_type: "task.release".to_string(),
                            status: "success".to_string(),
                            task_id: Some(task_id.clone()),
                            payload: serde_json::json!({
                                "assigned_to": "",
                                "previous_assignee": agent_id,
                                "reason": reason,
                            }),
                            actor: "decapod".to_string(),
                        };
                        append_event(conn, &ev)?;
                        insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
                    }
                }

                if checkout.is_none() {
                    conn.execute(
                        "DELETE FROM task_owners WHERE agent_id = ?1",
                        crate::core::db::params![agent_id],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                    clear_agent_category_claims(conn, agent_id, &ts)?;
                    conn.execute(
                        "UPDATE agents
                         SET status = 'expired', updated_at = ?1
                         WHERE agent_id = ?2",
                        crate::core::db::params![ts, agent_id],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                }

                let mut payload = serde_json::json!({
                    "agent_id": agent_id,
                    "reason": reason,
                });
                if checkout.is_some() {
                    payload["scope"] = serde_json::json!("checkout");
                }

                let ev = TodoEvent {
                    ts: ts.clone(),
                    event_id: crate::core::ulid::new_ulid(),
                    event_type: "agent.session.cleanup".to_string(),
                    status: "success".to_string(),
                    task_id: None,
                    payload,
                    actor: "decapod".to_string(),
                };
                append_event(conn, &ev)?;
                insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
            }

            Ok(released_count)
        },
    )
}

fn list_claimable_tasks_for_agent(
    root: &Path,
    agent_id: &str,
    max_claims: usize,
) -> Result<Vec<String>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    broker.with_conn(
        &db_path,
        "decapod",
        None,
        "todo.heartbeat.autoclaim.scan",
        |conn| {
            ensure_schema(conn)?;
            let claims = load_agent_category_claims(conn, agent_id)?;
            let claimed_categories: HashSet<String> =
                claims.into_iter().map(|c| c.category).collect();

            let mut stmt = conn
                .prepare(
                    "SELECT id, category, assigned_to
                     FROM tasks
                     WHERE status = 'open'
                       AND (assigned_to = '' OR assigned_to = ?1)
                     ORDER BY
                         CASE priority
                             WHEN 'critical' THEN 0
                             WHEN 'high' THEN 1
                             WHEN 'medium' THEN 2
                             WHEN 'low' THEN 3
                             ELSE 4
                         END ASC,
                         created_at ASC",
                )
                .map_err(error::DecapodError::StorageError)?;
            let rows = stmt
                .query_map(crate::core::db::params![agent_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(error::DecapodError::StorageError)?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, category, assigned_to) = row.map_err(error::DecapodError::StorageError)?;
                // Already assigned to this agent, uncategorized, or category owned by agent.
                let claimable = assigned_to == agent_id
                    || category.is_empty()
                    || claimed_categories.contains(&category);
                if claimable {
                    ids.push(id);
                    if ids.len() >= max_claims {
                        break;
                    }
                }
            }
            Ok(ids)
        },
    )
}

fn repo_root_from_store_root(store_root: &Path) -> Result<PathBuf, error::DecapodError> {
    store_root
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            error::DecapodError::ValidationError(
                "unable to resolve repo root from store root".to_string(),
            )
        })
}

fn summarize_task_context(
    store: &Store,
    task: &Task,
) -> Result<serde_json::Value, error::DecapodError> {
    let _ = store;
    let ambient = serde_json::Value::Null;

    Ok(serde_json::json!({
        "task_id": task.id,
        "title": task.title,
        "priority": task.priority,
        "category": task.category,
        "knowledge": ambient
    }))
}

fn record_task_lesson(
    store: &Store,
    task: &Task,
    agent_id: &str,
    context_summary: &serde_json::Value,
) {
    let lesson_id = format!("K_{}", crate::core::ulid::new_ulid());
    let provenance = format!("event:{}", task.id);
    let lesson_title = format!("Lesson: {}", task.title);
    let lesson_content = format!(
        "Agent {} completed task {} using worker loop.\nContext summary: {}",
        agent_id,
        task.id,
        serde_json::to_string(context_summary).unwrap_or_else(|_| "{}".to_string())
    );
    if let Err(e) = knowledge::add_knowledge(
        store,
        knowledge::AddKnowledgeParams {
            id: &lesson_id,
            title: &lesson_title,
            content: &lesson_content,
            provenance: &provenance,
            claim_id: None,
            merge_key: None,
            conflict_policy: knowledge::KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
    ) {
        eprintln!(
            "warning: failed to persist durable task lesson '{}' for task '{}': {e}",
            lesson_id, task.id
        );
    }

    let _ = federation::add_node(
        store,
        &format!("Lesson from task {}", task.id),
        "lesson",
        "notable",
        "agent_inferred",
        &lesson_content,
        &provenance,
        "lesson,worker,autonomy",
        "repo",
        None,
        "decapod",
    );
    let _ = federation::refresh_derived_files(store);
}

fn run_worker_loop(
    store: &Store,
    agent_id: &str,
    preferred_task_id: Option<&str>,
    max_tasks: usize,
    lesson: bool,
    autoclose: bool,
) -> Result<serde_json::Value, error::DecapodError> {
    let root = &store.root;
    let heartbeat = record_heartbeat(root, agent_id)?;
    let mut claimable = list_claimable_tasks_for_agent(root, agent_id, max_tasks)?;
    if let Some(task_id) = preferred_task_id {
        claimable.retain(|id| id != task_id);
        claimable.insert(0, task_id.to_string());
        claimable.truncate(max_tasks);
    }
    let repo_root = repo_root_from_store_root(root)?;
    let mut processed = Vec::new();
    let mut skipped = Vec::new();

    for task_id in claimable {
        let claim_out = claim_task(root, &task_id, agent_id, ClaimMode::Exclusive)?;
        let claim_status = claim_out
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("error");
        if claim_status != "ok" {
            skipped.push(serde_json::json!({
                "task_id": task_id,
                "reason": "claim_failed",
                "claim": claim_out
            }));
            continue;
        }

        let Some(task) = get_task(root, &task_id)? else {
            skipped.push(serde_json::json!({
                "task_id": task_id,
                "reason": "task_missing_after_claim"
            }));
            continue;
        };

        let context_summary = summarize_task_context(store, &task)?;
        let _ = comment_task(
            root,
            &task_id,
            &format!(
                "worker.run context={} actor={}",
                serde_json::to_string(&context_summary).unwrap_or_else(|_| "{}".to_string()),
                agent_id
            ),
        );

        let prepared = verify::prepare_verified_completion(store, &repo_root, &task_id, vec![]);
        let (done_out, baseline_status, baseline_error) = match prepared {
            Ok(proof) => {
                let done = update_status_with_verification(
                    store,
                    &task_id,
                    proof.expected_revision(),
                    proof.expected_status(),
                    "done",
                    "task.done",
                    serde_json::json!({"reason":"worker_loop_execution", "actor":agent_id}),
                    Some(&proof),
                    None,
                )?;
                let passed = done.get("status").and_then(|v| v.as_str()) == Some("ok");
                (done, if passed { "ok" } else { "error" }, None)
            }
            Err(error) => (
                serde_json::json!({"status":"error", "reason":"verification_failed"}),
                "error",
                Some(error.to_string()),
            ),
        };

        if lesson && baseline_status == "ok" {
            record_task_lesson(store, &task, agent_id, &context_summary);
        }

        let archive_out = if autoclose && baseline_status == "ok" {
            match get_task(root, &task_id)? {
                Some(current) => match update_status(
                    store,
                    &task_id,
                    current.revision,
                    &current.status,
                    "archived",
                    "task.archive",
                    serde_json::json!({
                        "reason": "worker_loop_autoclose",
                        "actor": agent_id
                    }),
                ) {
                    Ok(out) => Some(out),
                    Err(e) => Some(serde_json::json!({
                        "status": "error",
                        "error": e.to_string(),
                    })),
                },
                None => Some(serde_json::json!({
                    "status": "not_found",
                    "id": task_id,
                })),
            }
        } else {
            None
        };

        let _ = record_task_event(
            root,
            "task.worker.run",
            Some(&task_id),
            serde_json::json!({
                "agent_id": agent_id,
                "context_summary": context_summary,
                "lesson": lesson,
                "autoclose": autoclose,
                "baseline_status": baseline_status,
                "baseline_error": baseline_error
            }),
        );

        processed.push(serde_json::json!({
            "task_id": task_id,
            "done": done_out,
            "archive": archive_out,
            "baseline_status": baseline_status,
        }));
    }

    Ok(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.worker.run",
        "status": "ok",
        "root": root.to_string_lossy(),
        "agent_id": agent_id,
        "heartbeat": heartbeat,
        "processed": processed,
        "skipped": skipped,
    }))
}

fn list_agent_presence(
    root: &Path,
    agent: Option<&str>,
) -> Result<Vec<AgentPresence>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    broker.with_conn(&db_path, "decapod", None, "todo.presence", |conn| {
        ensure_schema(conn)?;
        let mut query =
            "SELECT agent_id, last_seen, status, updated_at FROM agents WHERE 1=1".to_string();
        let mut params: Vec<String> = Vec::new();
        if let Some(agent_id) = agent {
            query.push_str(" AND agent_id = ?");
            params.push(agent_id.to_string());
        }
        query.push_str(" ORDER BY last_seen DESC");

        let mut stmt = conn
            .prepare(&query)
            .map_err(error::DecapodError::StorageError)?;
        let rows = stmt
            .query_map(
                crate::core::db::params_from_iter(params.iter().map(|p| p as &dyn ToSql)),
                |row| {
                    Ok(AgentPresence {
                        agent_id: row.get(0)?,
                        last_seen: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        status: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                },
            )
            .map_err(error::DecapodError::StorageError)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(error::DecapodError::StorageError)?);
        }
        Ok(out)
    })
}

fn get_agent_trust_level(conn: &Connection, agent_id: &str) -> Result<String, error::DecapodError> {
    let level: Option<String> = conn
        .query_row(
            "SELECT trust_level FROM agents WHERE agent_id = ?1",
            params![agent_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    Ok(level.unwrap_or_else(|| "basic".to_string()))
}

fn trust_level_to_int(level: &str) -> i32 {
    match level {
        "untrusted" => 0,
        "basic" => 1,
        "verified" => 2,
        "core" => 3,
        _ => 1,
    }
}

fn get_risk_zone_policy(
    conn: &Connection,
    zone_name: &str,
) -> Result<Option<(String, bool)>, error::DecapodError> {
    conn.query_row(
        "SELECT required_trust_level, requires_approval FROM risk_zones WHERE zone_name = ?1",
        crate::core::db::params![zone_name],
        |row| {
            let required_trust: String = row.get(0)?;
            let requires_approval: i64 = row.get(1)?;
            Ok((required_trust, requires_approval != 0))
        },
    )
    .optional()
    .map_err(error::DecapodError::StorageError)
}

fn enforce_operation_policy(
    root: &Path,
    conn: &Connection,
    zone_name: &str,
    agent_id: &str,
    target_id: &str,
    prepared_basic_shared_policy: Option<&str>,
) -> Result<bool, error::DecapodError> {
    let Some((required_trust, requires_approval)) = get_risk_zone_policy(conn, zone_name)? else {
        return Ok(false);
    };

    let current_level = if zone_name == "todo.handoff" {
        // Preserve the broker's existing cooperative operator identity model.
        policy::actor_trust_level_on_conn(conn, agent_id)?
    } else {
        get_agent_trust_level(conn, agent_id)?
    };
    let basic_shared_policy_used = zone_name == "todo.claim.shared"
        && current_level == "basic"
        && required_trust == "verified"
        && prepared_basic_shared_policy.is_some();
    if trust_level_to_int(&current_level) < trust_level_to_int(&required_trust)
        && !basic_shared_policy_used
    {
        return Err(error::DecapodError::ValidationError(format!(
            "Policy gate denied for {zone_name}: agent '{agent_id}' trust '{current_level}' < required '{required_trust}'"
        )));
    }

    if requires_approval {
        let store = Store {
            kind: crate::core::store::StoreKind::Repo,
            root: root.to_path_buf(),
        };
        let level = policy::RiskLevel::HIGH;
        if !policy::human_in_loop_required(&store, zone_name, level, true) {
            return Ok(basic_shared_policy_used);
        }
        if !policy::check_approval_on_conn(conn, zone_name, Some(target_id), "global")? {
            return Err(error::DecapodError::ValidationError(format!(
                "Policy gate denied for {zone_name} on {target_id}: missing approval. Run `decapod govern policy eval --command '{zone_name}' --path '{target_id}'` to get the approval command."
            )));
        }
    }
    Ok(basic_shared_policy_used)
}

fn record_basic_shared_claim_policy_use(
    conn: &Connection,
    task_id: &str,
    agent_id: &str,
    primary_owner: &str,
    config_digest: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    append_event(
        conn,
        &TodoEvent {
            ts: ts.to_owned(),
            event_id: crate::core::ulid::new_ulid(),
            event_type: "policy.basic_shared_claim.used".into(),
            status: "success".into(),
            task_id: Some(task_id.to_owned()),
            actor: agent_id.to_owned(),
            payload: serde_json::json!({
                "policy": "governance.allow_basic_shared_claims",
                "config_digest": config_digest,
                "agent_label": agent_id,
                "primary_owner_label": primary_owner,
                "identity_assurance": "cooperative_not_authenticated"
            }),
        },
    )
}

pub fn check_trust_level(
    root: &Path,
    agent_id: &str,
    required_level: &str,
) -> Result<bool, error::DecapodError> {
    if crate::core::state_runtime::is_state_store_root(root) {
        let current_level = if matches!(agent_id, "decapod" | "cli" | "operator") {
            "core"
        } else {
            "basic"
        };
        return Ok(trust_level_to_int(current_level) >= trust_level_to_int(required_level));
    }
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.trust.check", |conn| {
        ensure_schema(conn)?;
        let current_level = get_agent_trust_level(conn, agent_id)?;
        Ok(trust_level_to_int(&current_level) >= trust_level_to_int(required_level))
    })
}

pub fn initialize_todo_db(root: &Path) -> Result<(), error::DecapodError> {
    if crate::core::state_runtime::is_memoria_backed_store_root(root) {
        return Ok(());
    }
    fs::create_dir_all(root).map_err(error::DecapodError::IoError)?;
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    broker.with_conn(&db_path, "decapod", None, "todo.init", |conn| {
        crate::core::storage_scope::ensure(conn, root)?;
        ensure_schema(conn)?;
        Ok(())
    })?;
    Ok(())
}

pub(crate) const COMPONENT_NAMES: &[&str] = &[
    "application_development",
    "architecture",
    "artificial_intelligence",
    "design_and_style",
    "development_lifecycle",
    "documentation",
    "languages",
    "platform_engineering",
    "project_management",
    "specialized_domains",
];

fn scope_from_dir(p: &str) -> String {
    let path = Path::new(p);
    for component_name in COMPONENT_NAMES {
        if path.file_name().map(|s| s.to_string_lossy().to_lowercase())
            == Some(component_name.to_string())
            || p.to_lowercase().contains(&format!("/{component_name}/"))
        {
            return component_name.to_string();
        }
    }
    "root".to_string()
}

const TODO_TASK_TYPES: &[&str] = &[
    "aiml", "apis", "appl", "arch", "bend", "bugs", "cicd", "code", "data", "desn", "devx", "docs",
    "feat", "fend", "lang", "perf", "plat", "proj", "refa", "root", "secu", "spec", "test",
];

fn task_type_from_scope(scope: &str) -> &'static str {
    match scope {
        "application_development" => "appl",
        "architecture" => "arch",
        "artificial_intelligence" => "aiml",
        "design_and_style" => "desn",
        "development_lifecycle" => "devx",
        "documentation" => "docs",
        "languages" => "lang",
        "platform_engineering" => "plat",
        "project_management" => "proj",
        "specialized_domains" => "spec",
        _ => "root",
    }
}

fn task_type_from_category(category: &str) -> Option<&'static str> {
    match category {
        "features" => Some("feat"),
        "bugs" => Some("bugs"),
        "docs" => Some("docs"),
        "ci" => Some("cicd"),
        "refactor" => Some("refa"),
        "tests" => Some("test"),
        "security" => Some("secu"),
        "performance" => Some("perf"),
        "backend" => Some("bend"),
        "frontend" => Some("fend"),
        "api" => Some("apis"),
        "database" => Some("data"),
        _ => None,
    }
}

fn task_type_from_content(title: &str, tags: &str) -> &'static str {
    let text = format!("{title} {tags}").to_ascii_lowercase();
    if text.contains("test") || text.contains("spec") || text.contains("qa") {
        return "test";
    }
    if text.contains("doc") || text.contains("readme") {
        return "docs";
    }
    if text.contains("arch") || text.contains("design") {
        return "arch";
    }
    if text.contains("perf") || text.contains("latency") || text.contains("optimiz") {
        return "perf";
    }
    if text.contains("security") || text.contains("auth") {
        return "secu";
    }
    if text.contains("ci") || text.contains("pipeline") || text.contains("workflow") {
        return "cicd";
    }
    if text.contains("bug") || text.contains("fix") {
        return "bugs";
    }
    "code"
}

fn infer_task_type(scope: &str, category: &str, title: &str, tags: &str) -> String {
    task_type_from_category(category)
        .unwrap_or_else(|| {
            let from_scope = task_type_from_scope(scope);
            if from_scope == "root" {
                task_type_from_content(title, tags)
            } else {
                from_scope
            }
        })
        .to_string()
}

fn make_task_id(task_type: &str) -> String {
    let body: String = crate::core::ulid::new_ulid()
        .to_string()
        .to_ascii_lowercase()
        .chars()
        .take(16)
        .collect();
    format!("{task_type}_{body}")
}

fn task_hash_from_id(task_id: &str) -> String {
    let body = task_id
        .split_once('_')
        .map(|(_, suffix)| suffix)
        .unwrap_or(task_id);
    body.chars()
        .take(6)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn validate_priority(s: &str) -> Result<String, String> {
    match s {
        "high" | "medium" | "low" => Ok(s.to_string()),
        _ => Err(format!(
            "Invalid priority: {s}. Must be one of: high, medium, low"
        )),
    }
}

fn append_event(conn: &Connection, ev: &TodoEvent) -> Result<(), error::DecapodError> {
    crate::core::events::append_on_conn(
        conn,
        crate::core::events::TODO,
        &serde_json::to_value(ev)
            .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?,
    )?;
    Ok(())
}

/// Historical dual-write into `task_events`. After #1127 the unified `events`
/// table (via `append_event` → `events::append_on_conn`) is the sole writer.
/// Call sites that still pair `append_event` + `insert_event` keep compiling;
/// this is intentionally a no-op so events are only written once.
fn insert_event(_conn: &Connection, _ev: &TodoEvent) -> SqlResult<()> {
    Ok(())
}

pub fn record_task_event(
    root: &Path,
    event_type: &str,
    task_id: Option<&str>,
    payload: JsonValue,
) -> Result<(), error::DecapodError> {
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    broker.with_conn(&db_path, "decapod", None, event_type, |conn| {
        ensure_schema(conn)?;
        let ev = TodoEvent {
            ts: ts.clone(),
            event_id: crate::core::ulid::new_ulid(),
            event_type: event_type.to_string(),
            status: "success".to_string(),
            task_id: task_id.map(|s| s.to_string()),
            payload,
            actor: "decapod".to_string(),
        };
        append_event(conn, &ev)?;
        insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
        Ok(())
    })
}

/// Infer category from task title and tags by matching against known categories
fn infer_category_from_task(
    conn: &Connection,
    title: &str,
    tags: &str,
) -> Result<Option<String>, error::DecapodError> {
    let search_text = format!("{} {}", title.to_lowercase(), tags.to_lowercase());

    let mut stmt = conn
        .prepare("SELECT name, keywords FROM categories")
        .map_err(error::DecapodError::StorageError)?;

    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(error::DecapodError::StorageError)?;

    for row_result in rows {
        let (category_name, keywords) = row_result.map_err(error::DecapodError::StorageError)?;
        let keywords_list: Vec<&str> = keywords.split(',').map(|k| k.trim()).collect();

        for keyword in keywords_list {
            if !keyword.is_empty() && search_text.contains(keyword) {
                return Ok(Some(category_name));
            }
        }
    }

    Ok(None)
}

/// Find an agent that's currently working on tasks in this category
fn find_agent_for_category(
    conn: &Connection,
    category: &str,
    now_ts: &str,
) -> Result<Option<String>, error::DecapodError> {
    if let Some(agent) = get_category_owner(conn, category)? {
        if is_agent_stale(conn, &agent, now_ts, AGENT_EVICT_TIMEOUT_SECS)? {
            return Ok(None);
        }
        return Ok(Some(agent));
    }

    let agent: Option<String> = conn
        .query_row(
            "SELECT assigned_to FROM tasks
             WHERE category = ?
             AND assigned_to != ''
             AND status NOT IN ('done', 'archived')
             LIMIT 1",
            [category],
            |row| row.get(0),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;

    Ok(agent)
}

fn get_category_owner(
    conn: &Connection,
    category: &str,
) -> Result<Option<String>, error::DecapodError> {
    let mut stmt = conn
        .prepare("SELECT agent_id, category_claims_json FROM agents")
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(error::DecapodError::StorageError)?;
    for row in rows {
        let (agent_id, claims_json) = row.map_err(error::DecapodError::StorageError)?;
        let claims: Vec<AgentCategoryClaimEntry> =
            serde_json::from_str(&claims_json).unwrap_or_default();
        if claims.iter().any(|c| c.category == category) {
            return Ok(Some(agent_id));
        }
    }
    Ok(None)
}

fn parse_owners_input(owners: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for owner in owners
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
    {
        if seen.insert(owner.clone()) {
            out.push(owner);
        }
    }
    out
}

fn parse_dependency_ids(depends_on: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for dep in depends_on
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
    {
        if seen.insert(dep.clone()) {
            out.push(dep);
        }
    }
    out
}

fn load_dependency_readiness(
    conn: &Connection,
    task_id: &str,
) -> Result<DependencyReadiness, error::DecapodError> {
    let depends_on: Option<String> = conn
        .query_row(
            "SELECT depends_on FROM tasks WHERE id = ?1",
            [task_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    let Some(depends_on) = depends_on else {
        return Ok(DependencyReadiness::unobserved());
    };

    let dependency_ids = parse_dependency_ids(&depends_on);
    if dependency_ids.is_empty() {
        return Ok(DependencyReadiness::ready());
    }
    let mut dependencies = Vec::with_capacity(dependency_ids.len());
    for dependency_id in dependency_ids {
        let row: Option<(String, Option<String>, Option<String>, i64)> = conn
            .query_row(
                "SELECT t.status, v.last_verified_status, v.verification_artifacts, t.revision
                 FROM tasks t
                 LEFT JOIN task_verification v ON v.todo_id = t.id
                 WHERE t.id = ?1",
                [&dependency_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(error::DecapodError::StorageError)?;
        let node = match row {
            Some((status, validation_status, artifacts_raw, revision)) => {
                let artifacts = artifacts_raw
                    .as_deref()
                    .filter(|raw| !raw.trim().is_empty())
                    .and_then(|raw| serde_json::from_str::<JsonValue>(raw).ok());
                let validation_status = effective_verification_status(
                    validation_status.as_deref(),
                    artifacts.as_ref(),
                    &dependency_id,
                    revision,
                )
                .map(str::to_string);
                DependencyNodeView {
                    task_id: dependency_id.clone(),
                    status,
                    validation_status,
                    proof_refs: work_claim::proof_refs(&dependency_id, artifacts.as_ref()),
                }
            }
            None => DependencyNodeView {
                task_id: dependency_id,
                status: "missing".to_string(),
                validation_status: None,
                proof_refs: Vec::new(),
            },
        };
        dependencies.push(node);
    }

    let mut stmt = conn
        .prepare("SELECT id, depends_on FROM tasks ORDER BY id")
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(error::DecapodError::StorageError)?;
    let mut edges = Vec::new();
    for row in rows {
        let (source_id, raw_dependencies) = row.map_err(error::DecapodError::StorageError)?;
        for dependency_id in parse_dependency_ids(&raw_dependencies) {
            edges.push((source_id.clone(), dependency_id));
        }
    }

    Ok(fleet_coord::evaluate_dependency_readiness(
        task_id,
        dependencies,
        &edges,
    ))
}

fn env_bool(name: &str, default_value: bool) -> bool {
    match env::var(name) {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default_value,
    }
}

fn sync_task_dependencies(
    conn: &Connection,
    task_id: &str,
    depends_on: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    conn.execute(
        "DELETE FROM task_dependencies WHERE task_id = ?1",
        crate::core::db::params![task_id],
    )
    .map_err(error::DecapodError::StorageError)?;

    for dep_id in parse_dependency_ids(depends_on) {
        let dep_exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks WHERE id = ?1)",
                crate::core::db::params![dep_id],
                |row| row.get(0),
            )
            .map_err(error::DecapodError::StorageError)?;
        if !dep_exists {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO task_dependencies(id, task_id, depends_on_task_id, created_at)
             VALUES(?1, ?2, ?3, ?4)",
            crate::core::db::params![crate::core::ulid::new_ulid(), task_id, dep_id, ts],
        )
        .map_err(error::DecapodError::StorageError)?;
    }
    Ok(())
}

fn backfill_task_dependencies(conn: &Connection) -> Result<(), error::DecapodError> {
    let mut stmt = conn
        .prepare("SELECT id, depends_on, created_at FROM tasks")
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(error::DecapodError::StorageError)?;
    for row in rows {
        let (task_id, depends_on, created_at) = row.map_err(error::DecapodError::StorageError)?;
        sync_task_dependencies(conn, &task_id, &depends_on, &created_at)?;
    }
    Ok(())
}

fn upsert_task_owner(
    conn: &Connection,
    task_id: &str,
    agent_id: &str,
    claim_type: &str,
    ts: &str,
) -> Result<String, error::DecapodError> {
    let candidate_id = crate::core::ulid::new_ulid();
    conn.execute(
        "INSERT INTO task_owners(id, task_id, agent_id, claimed_at, claim_type)
         VALUES(?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(task_id, agent_id) DO UPDATE SET
             claim_type = excluded.claim_type,
             claimed_at = excluded.claimed_at",
        crate::core::db::params![candidate_id, task_id, agent_id, ts, claim_type],
    )
    .map_err(error::DecapodError::StorageError)?;
    conn.query_row(
        "SELECT id FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
        crate::core::db::params![task_id, agent_id],
        |row| row.get(0),
    )
    .map_err(error::DecapodError::StorageError)
}

fn mutation_actor(payload: Option<&JsonValue>) -> String {
    payload
        .and_then(|value| value.get("actor"))
        .and_then(JsonValue::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            env::var("DECAPOD_AGENT_ID")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| "decapod".to_string())
}

/// Resolve the acting agent for `todo claim` / `renew` / `yield`, failing closed
/// with `AGENT_IDENTITY_FORGED` whenever an explicit `--agent` conflicts with
/// the authenticated `DECAPOD_AGENT_ID` session identity (#2681).
fn resolve_and_verify_claim_actor(
    explicit_agent: Option<&str>,
) -> Result<String, error::DecapodError> {
    let authenticated = crate::current_agent_id();
    if let Some(raw) = explicit_agent {
        let trimmed = raw.trim();
        if authoring::is_missing_or_unknown_actor(trimmed) {
            return Err(authoring::authoring_actor_required_error());
        }
        if !authoring::is_missing_or_unknown_actor(&authenticated) && trimmed != authenticated {
            return Err(error::DecapodError::ValidationError(format!(
                "AGENT_IDENTITY_FORGED: explicit --agent '{trimmed}' conflicts with authenticated DECAPOD_AGENT_ID '{authenticated}'"
            )));
        }
        return Ok(trimmed.to_string());
    }
    Ok(authenticated)
}

struct OwnershipClaimRecord<'a> {
    task_id: &'a str,
    agent_id: &'a str,
    claim_type: &'a str,
    claim_id: &'a str,
    actor: &'a str,
    ts: &'a str,
}

fn write_ownership_claim_event(
    _root: &Path,
    conn: &Connection,
    claim: &OwnershipClaimRecord<'_>,
) -> Result<(), error::DecapodError> {
    let ev = TodoEvent {
        ts: claim.ts.to_string(),
        event_id: crate::core::ulid::new_ulid(),
        event_type: "ownership.claim".to_string(),
        status: "success".to_string(),
        task_id: Some(claim.task_id.to_string()),
        payload: serde_json::json!({
            "agent_id": claim.agent_id,
            "claim_type": claim.claim_type,
            "claim_id": claim.claim_id,
        }),
        actor: claim.actor.to_string(),
    };
    append_event(conn, &ev)?;
    insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn fetch_task_owners(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<TaskOwner>, error::DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT agent_id, claim_type, claimed_at FROM task_owners WHERE task_id = ? ORDER BY claimed_at",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([task_id], |row| {
            Ok(TaskOwner {
                agent_id: row.get(0)?,
                claim_type: row.get(1)?,
                claimed_at: row.get(2)?,
            })
        })
        .map_err(error::DecapodError::StorageError)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(error::DecapodError::StorageError)?);
    }
    Ok(out)
}

fn primary_owner_from_owners(owners: &[TaskOwner]) -> Option<String> {
    owners
        .iter()
        .find(|o| o.claim_type == "primary")
        .or_else(|| owners.first())
        .map(|o| o.agent_id.clone())
}

fn sync_legacy_owner_column(conn: &Connection, task_id: &str) -> Result<(), error::DecapodError> {
    let owners = fetch_task_owners(conn, task_id)?;
    let primary_owner = primary_owner_from_owners(&owners).unwrap_or_default();
    conn.execute(
        "UPDATE tasks SET owner = ?1 WHERE id = ?2",
        crate::core::db::params![primary_owner, task_id],
    )
    .map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn event_inner_payload(raw: &JsonValue) -> JsonValue {
    // New writers store the full TodoEvent JSON in events.payload; legacy
    // task_events migration stored only the inner payload object.
    if raw.get("comment").is_some() || raw.get("kind").is_some() {
        raw.clone()
    } else if let Some(inner) = raw.get("payload") {
        inner.clone()
    } else {
        raw.clone()
    }
}

fn fetch_task_comments(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<TaskComment>, error::DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
             FROM events
             WHERE stream = 'todo'
               AND subject_id = ?1
               AND event_type = 'task.comment'
             ORDER BY seq ASC, ts ASC, event_id ASC",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([task_id], |row| {
            let event_id: String = row.get(0)?;
            let ts: String = row.get(1)?;
            let event_type: String = row.get(2)?;
            let actor: String = row.get(3)?;
            let subject_kind: Option<String> = row.get(4)?;
            let subject_id: Option<String> = row.get(5)?;
            let payload: String = row.get(6)?;
            let raw: JsonValue = crate::core::events::reconstruct_stored_payload(
                "todo",
                &event_id,
                &ts,
                &event_type,
                &actor,
                subject_kind.as_deref(),
                subject_id.as_deref(),
                &payload,
            )
            .unwrap_or_else(|_| serde_json::from_str(&payload).unwrap_or(JsonValue::Null));
            let payload = event_inner_payload(&raw);
            Ok(TaskComment {
                ts,
                actor,
                comment: payload
                    .get("comment")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                kind: payload
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .map_err(error::DecapodError::StorageError)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(error::DecapodError::StorageError)?);
    }
    Ok(out)
}

fn write_task_comment_event(
    _root: &Path,
    conn: &Connection,
    task_id: &str,
    actor: &str,
    comment: &str,
    payload_extra: JsonValue,
    ts: &str,
) -> Result<(), error::DecapodError> {
    crate::core::storage_contracts::validate_task_comment(task_id, actor, comment)?;
    let mut payload = serde_json::json!({ "comment": comment });
    if let (Some(payload_obj), Some(extra_obj)) =
        (payload.as_object_mut(), payload_extra.as_object())
    {
        for (key, value) in extra_obj {
            payload_obj.insert(key.clone(), value.clone());
        }
    }

    let ev = TodoEvent {
        ts: ts.to_string(),
        event_id: crate::core::ulid::new_ulid(),
        event_type: "task.comment".to_string(),
        status: "success".to_string(),
        task_id: Some(task_id.to_string()),
        payload,
        actor: actor.to_string(),
    };
    append_event(conn, &ev)?;
    insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn set_task_owners(
    root: &Path,
    conn: &Connection,
    task_id: &str,
    owners: &[String],
    actor: &str,
    ts: &str,
) -> Result<(), error::DecapodError> {
    let existing = fetch_task_owners(conn, task_id)?;
    let existing_agents: HashSet<String> = existing.iter().map(|o| o.agent_id.clone()).collect();
    let desired_agents: HashSet<String> = owners.iter().cloned().collect();

    for removed_agent in existing_agents.difference(&desired_agents) {
        conn.execute(
            "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
            crate::core::db::params![task_id, removed_agent],
        )
        .map_err(error::DecapodError::StorageError)?;
        let ev = TodoEvent {
            ts: ts.to_string(),
            event_id: crate::core::ulid::new_ulid(),
            event_type: "ownership.release".to_string(),
            status: "success".to_string(),
            task_id: Some(task_id.to_string()),
            payload: serde_json::json!({
                "agent_id": removed_agent,
            }),
            actor: actor.to_string(),
        };
        append_event(conn, &ev)?;
        insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
    }

    for (idx, agent_id) in owners.iter().enumerate() {
        let claim_type = if idx == 0 { "primary" } else { "secondary" };
        let claim_id = upsert_task_owner(conn, task_id, agent_id, claim_type, ts)?;
        write_ownership_claim_event(
            root,
            conn,
            &OwnershipClaimRecord {
                task_id,
                agent_id,
                claim_type,
                claim_id: &claim_id,
                actor,
                ts,
            },
        )?;
    }

    sync_legacy_owner_column(conn, task_id)?;
    Ok(())
}

pub fn add_task(root: &Path, args: &TodoCommand) -> Result<serde_json::Value, error::DecapodError> {
    add_task_for_actor(root, args, None)
}

pub fn add_task_for_actor(
    root: &Path,
    args: &TodoCommand,
    explicit_actor: Option<&str>,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        let journal = CloudTodoJournal::machine()?;
        return run_cloud_todo_command_with_factory(
            &project_root,
            args,
            &cloud,
            &identity,
            &factory,
            None,
            Some(&journal),
        );
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::add_task_state(&sidecar, root, args, explicit_actor);
    }
    add_task_local_for_actor(root, args, explicit_actor)
}

pub(crate) fn add_task_local(
    root: &Path,
    args: &TodoCommand,
) -> Result<serde_json::Value, error::DecapodError> {
    add_task_local_for_actor(root, args, None)
}

pub(crate) fn add_task_local_for_actor(
    root: &Path,
    args: &TodoCommand,
    explicit_actor: Option<&str>,
) -> Result<serde_json::Value, error::DecapodError> {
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
        .map_err(error::DecapodError::IoError)?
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
    let ts = now_iso();
    let intent_ref = format!("intent:todo.add:{}", crate::core::ulid::new_ulid());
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
    let normalized_depends_on = validated_collections.depends_on_csv;
    let normalized_blocks = validated_collections.blocks_csv;

    let actor = explicit_actor
        .filter(|value| !value.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| mutation_actor(None));
    let broker = match explicit_actor.filter(|value| !value.trim().is_empty()) {
        Some(caller) => DbBroker::new(root).with_caller_agent_id(caller),
        None => DbBroker::new(root),
    };
    let db_path = todo_db_path(root);
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: root.to_path_buf(),
    };
    let (task_id, task_hash, consolidation) = with_task_journal(
        &broker,
        &db_path,
        &actor,
        Some(&intent_ref),
        "todo.add",
        TaskJournalSelection::NewTasks,
        |conn| {
            ensure_schema(conn)?;

            // A matching title is not task identity. Distinct requests stay
            // distinct even when their titles are identical.
            let _ = (&primary_owner, description);

            // Infer category from tags or title for auto-assignment.
            let inferred_category = infer_category_from_task(conn, title, &effective_tags)?;
            let category = inferred_category.clone().unwrap_or_default();
            let task_type = infer_task_type(&scope, &category, title, &effective_tags);
            let task_id = make_task_id(&task_type);
            let task_hash = task_hash_from_id(&task_id);

            // Category expertise is a routing hint. It is not task custody and
            // it does not claim the category for the recommended agent.
            let routing_agent = if let Some(cat) = &inferred_category {
                find_agent_for_category(conn, cat, &ts)?
            } else {
                None
            };
            let assigned_to = String::new();
            let assigned_at: Option<String> = None;

            conn.execute(
            "INSERT INTO tasks(id, hash, title, description, tags, owner, due, ref, status, created_at, updated_at, completed_at, closed_at, dir_path, scope, parent_task_id, priority, depends_on, blocks, category, assigned_to, assigned_at, one_shot)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'open', ?9, ?10, NULL, NULL, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            crate::core::db::params![
                task_id,
                task_hash,
                title,
                description,
                effective_tags,
                primary_owner,
                due,
                r#ref,
                ts,
                ts,
                dir_abs,
                scope,
                parent,
                priority,
                normalized_depends_on,
                normalized_blocks,
                category,
                assigned_to,
                assigned_at,
                one_shot
            ],
        )?;
            sync_task_tags(conn, &task_id, &effective_tags)?;
            sync_task_dependencies(conn, &task_id, &normalized_depends_on, &ts)?;

            let mut payload = serde_json::json!({
                "intent_ref": intent_ref,
                "title": title,
                "description": description,
                "tags": effective_tags,
                "owner": primary_owner,
                "owners": owner_list.clone(),
                "due": due,
                "ref": r#ref,
                "dir_path": dir_abs,
                "scope": scope,
                "parent_task_id": parent,
                "priority": priority,
                "depends_on": normalized_depends_on,
                "blocks": normalized_blocks,
                "category": category,
                "hash": task_hash,
                "task_type": task_type,
            });

            if let Some(agent) = routing_agent
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert(
                    "routing_recommendation".to_string(),
                    serde_json::json!(agent),
                );
                obj.insert(
                    "routing_basis".to_string(),
                    serde_json::json!("category-expertise"),
                );
            }

            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "task.add".to_string(),
                status: "success".to_string(),
                task_id: Some(task_id.clone()),
                payload,
                actor: actor.clone(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
            federation::record_task_commitment_on_conn(
                conn,
                &store,
                &task_id,
                title,
                description,
                priority,
                &effective_tags,
            )?;

            for (idx, owner_agent) in owner_list.iter().enumerate() {
                let claim_type = if idx == 0 { "primary" } else { "secondary" };
                let claim_id = upsert_task_owner(conn, &task_id, owner_agent, claim_type, &ts)?;
                write_ownership_claim_event(
                    root,
                    conn,
                    &OwnershipClaimRecord {
                        task_id: &task_id,
                        agent_id: owner_agent,
                        claim_type,
                        claim_id: &claim_id,
                        actor: &actor,
                        ts: &ts,
                    },
                )?;
            }
            sync_legacy_owner_column(conn, &task_id)?;
            Ok((task_id, task_hash, None::<serde_json::Value>))
        },
    )?;

    if let Some(consolidation) = consolidation {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.add",
            "status": "ok",
            "root": root.to_string_lossy(),
            "id": task_id,
            "hash": task_hash,
            "new_task_created": false,
            "consolidated": true,
            "consolidation": consolidation,
        }));
    }

    let _ = federation::refresh_derived_files(&store);

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.add",
        "status": "ok",
        "root": root.to_string_lossy(),
        "id": task_id,
        "hash": task_hash,
    }))
}

pub fn update_status(
    store: &Store,
    id: &str,
    expected_revision: i64,
    expected_status: &str,
    new_status: &str,
    event_type: &str,
    payload: JsonValue,
) -> Result<serde_json::Value, error::DecapodError> {
    update_status_with_verification(
        store,
        id,
        expected_revision,
        expected_status,
        new_status,
        event_type,
        payload,
        None,
        None,
    )
}

#[cfg(test)]
pub(crate) fn complete_prepared_task_for_test(
    store: &Store,
    id: &str,
    proof: &verify::PreparedTodoVerification,
) -> Result<serde_json::Value, error::DecapodError> {
    update_status_with_verification(
        store,
        id,
        proof.expected_revision(),
        proof.expected_status(),
        "done",
        "task.done",
        serde_json::json!({}),
        Some(proof),
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn update_status_with_verification(
    store: &Store,
    id: &str,
    expected_revision: i64,
    expected_status: &str,
    new_status: &str,
    event_type: &str,
    payload: JsonValue,
    verification: Option<&verify::PreparedTodoVerification>,
    caller_expected_revision: Option<i64>,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some(exp) = caller_expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let effective_expected_revision = caller_expected_revision.unwrap_or(expected_revision);
    let ts = now_iso();
    let intent_ref = format!("intent:{}:{}", event_type, crate::core::ulid::new_ulid());
    let root = &store.root;
    let broker = DbBroker::new(root).with_target(id);
    let db_path = todo_db_path(root);

    // Risk Check
    let risk_map_path = root.join("RISKMAP.json");
    let risk_map = if risk_map_path.exists() {
        let content = std::fs::read_to_string(risk_map_path)?;
        serde_json::from_str(&content).unwrap_or(policy::RiskMap { zones: vec![] })
    } else {
        policy::RiskMap { zones: vec![] }
    };
    let (level, _) = policy::eval_risk(event_type, None, &risk_map);
    let requires_human =
        policy::human_in_loop_required(store, "global", level, policy::is_high_risk(level));

    let actor = mutation_actor(Some(&payload));
    let mut payload = payload;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert(
            "intent_ref".to_string(),
            serde_json::json!(intent_ref.clone()),
        );
        obj.insert(
            "expected_revision".to_string(),
            serde_json::json!(effective_expected_revision),
        );
        obj.insert(
            "expected_status".to_string(),
            serde_json::json!(expected_status),
        );
    }

    let result = match with_task_journal(
        &broker,
        &db_path,
        &actor,
        Some(&intent_ref),
        event_type,
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            // Check after acquiring the transaction so a grant revoked or
            // expired while waiting cannot authorize this mutation. Reuse the
            // held connection rather than opening another broker connection.
            if requires_human
                && !policy::check_approval_on_conn(conn, event_type, Some(id), "global")?
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "Action '{event_type}' on '{id}' is high risk and lacks approval. Run `decapod govern policy eval --command '{event_type}' --path '{id}'` to get the approval command."
                )));
            }

            let current: Option<(String, i64)> = conn
                .query_row(
                    "SELECT status, revision FROM tasks WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;
            let Some((actual_status, actual_revision)) = current else {
                return Ok(serde_json::json!({
                    "status": "not_found",
                    "id": id,
                }));
            };
            if let Some(exp) = caller_expected_revision
                && actual_revision != exp
            {
                return Err(error::DecapodError::revision_conflict(
                    id,
                    exp,
                    actual_revision,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }
            if actual_status != expected_status || actual_revision != effective_expected_revision {
                return Ok(serde_json::json!({
                    "status": "conflict",
                    "reason": "stale_task_revision",
                    "id": id,
                    "expected_status": expected_status,
                    "actual_status": actual_status,
                    "expected_revision": effective_expected_revision,
                    "actual_revision": actual_revision,
                }));
            }

            // Completion eligibility is checked under the same database transaction
            // as the status CAS and success event. CLI prechecks are advisory only.
            if new_status == "done" {
                if let Some(gate) = dependency_completion_gate_on_conn(conn, root, id)? {
                    return Ok(gate);
                }
                if let Some(proof) = verification {
                    if let Some(exp) = caller_expected_revision
                        && proof.expected_revision() != exp
                    {
                        return Err(error::DecapodError::revision_conflict(
                            id,
                            exp,
                            proof.expected_revision(),
                            "completion proof was prepared against a different revision; re-read task state and re-verify",
                        ));
                    }
                    if !proof.matches_task(id, actual_revision, &actual_status) {
                        return Ok(serde_json::json!({
                            "status": "conflict", "reason": "stale_completion_proof", "id": id
                        }));
                    }
                    proof.check_task_binding_on_connection(conn)?;
                } else if let Some(gate) = exclusive_lease_proof_gate_on_conn(conn, root, id)? {
                    return Ok(gate);
                }
            } else if verification.is_some() {
                return Err(error::DecapodError::ValidationError(
                    "Completion proof may only accompany the done transition".into(),
                ));
            }

            let changed = conn.execute(
                "UPDATE tasks
             SET status = ?1,
                 updated_at = ?2,
                 revision = revision + 1,
                 completed_at = CASE WHEN ?1 = 'done' THEN ?2 ELSE completed_at END,
                 closed_at = CASE WHEN ?1 = 'archived' THEN ?2 ELSE closed_at END
             WHERE id = ?3 AND status = ?4 AND revision = ?5",
                crate::core::db::params![
                    new_status,
                    ts,
                    id,
                    expected_status,
                    effective_expected_revision
                ],
            )?;
            if changed != 1 {
                if let Some(exp) = caller_expected_revision {
                    let observed: Option<i64> = conn
                        .query_row("SELECT revision FROM tasks WHERE id = ?1", [id], |row| {
                            row.get(0)
                        })
                        .optional()
                        .map_err(error::DecapodError::StorageError)?;
                    return Err(error::DecapodError::revision_conflict(
                        id,
                        exp,
                        observed
                            .map(|v| v.to_string())
                            .unwrap_or_else(|| "concurrent_update".to_string()),
                        "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                    ));
                }
                return Ok(serde_json::json!({
                    "status": "conflict",
                    "reason": "stale_task_revision",
                    "id": id,
                    "expected_status": expected_status,
                    "expected_revision": effective_expected_revision,
                }));
            }

            if let Some(proof) = verification {
                proof.commit_on_connection(conn)?;
            }
            if matches!(new_status, "done" | "archived") {
                authoring::retire_task_bindings_on_conn(conn, id, &actor, event_type, &ts)?;
            }
            if new_status == "done" {
                crate::core::effective_grant::transition_child_reservations_on_conn(
                    conn,
                    &ts,
                    &actor,
                    id,
                    crate::core::effective_grant::ReservationStatus::Consumed,
                )?;
            } else if new_status == "archived" {
                crate::core::effective_grant::transition_child_reservations_on_conn(
                    conn,
                    &ts,
                    &actor,
                    id,
                    crate::core::effective_grant::ReservationStatus::Released,
                )?;
            }

            let new_revision = effective_expected_revision + 1;
            if let Some(obj) = payload.as_object_mut() {
                obj.insert(
                    "previous_status".to_string(),
                    serde_json::json!(expected_status),
                );
                obj.insert("revision".to_string(), serde_json::json!(new_revision));
            }

            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: event_type.to_string(),
                status: "success".to_string(),
                task_id: Some(id.to_string()),
                payload: payload.clone(),
                actor: actor.clone(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
            Ok(serde_json::json!({
                "status": "ok",
                "id": id,
                "revision": new_revision,
            }))
        },
    ) {
        Ok(result) => result,
        Err(error::DecapodError::ValidationError(message))
            if message.starts_with("STORAGE_POOL_LOCK_TIMEOUT:") =>
        {
            serde_json::json!({
                "status": "conflict",
                "reason": "storage_contention",
                "id": id,
                "expected_status": expected_status,
                "expected_revision": expected_revision,
            })
        }
        Err(error) => return Err(error),
    };

    let changed = result.get("status").and_then(|v| v.as_str()) == Some("ok");
    if changed {
        let _ = DbBroker::cache_invalidate_key(&db_path, CLAIM_STATUS_CACHE_SCOPE, id);
    }

    // Create a lifecycle-change node for every successful task status transition.
    if changed {
        let source = format!("event:{id}");
        let anchor = federation::find_node_by_source(store, &source)
            .ok()
            .flatten();
        if let Ok(change_node) = federation::add_node(
            store,
            &format!("Task {id} status -> {new_status}"),
            "observation",
            "notable",
            "agent_inferred",
            &format!("Status transition recorded via {event_type} with intent_ref={intent_ref}"),
            &source,
            "task,status,change",
            "repo",
            None,
            "decapod",
        ) {
            if let Some(anchor_id) = anchor {
                let _ = federation::add_edge(store, &anchor_id, &change_node.id, "depends_on");
            }
            let _ = federation::refresh_derived_files(store);
        }
    }

    // Create federation node for proof when task is completed and link to intent
    if new_status == "done" && changed {
        // Find the original intent node (created at task.add)
        let intent_source = format!("event:{id}");
        let intent_node_id = federation::find_node_by_source(store, &intent_source)
            .ok()
            .flatten();

        // Create the proof node
        let proof_result = federation::add_node(
            store,
            &format!("Proof: Task {id} completed"),
            "decision",
            "notable",
            "agent_inferred",
            &format!(
                "Task {id} completion transition accepted; inspect attached verification evidence for proof scope."
            ),
            &intent_source,
            "proof,completion",
            "repo",
            None,
            "decapod",
        );

        // If we found the intent node and proof node was created, link them
        if let (Ok(proof), Some(intent_id)) = (proof_result, intent_node_id) {
            let _ = federation::add_edge(store, &intent_id, &proof.id, "depends_on");
        }

        // Refresh derived files after adding proof node
        let _ = federation::refresh_derived_files(store);
    }

    let mut output = serde_json::json!({
        "ts": ts,
        "cmd": event_type,
        "status": result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": result.clone(),
    });
    if let Some(result_obj) = result.as_object()
        && let Some(output_obj) = output.as_object_mut()
    {
        for (key, value) in result_obj {
            output_obj.insert(key.clone(), value.clone());
        }
    }
    Ok(output)
}

pub fn comment_task(
    root: &Path,
    id: &str,
    comment: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    comment_task_with_expected_revision(root, id, comment, None)
}

pub fn comment_task_with_expected_revision(
    root: &Path,
    id: &str,
    comment: &str,
    expected_revision: Option<i64>,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::comment_task_state(&sidecar, root, id, comment, expected_revision);
    }
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let ts = now_iso();
    let actor = {
        let current = crate::current_agent_id();
        if authoring::is_missing_or_unknown_actor(&current) {
            "decapod".to_string()
        } else {
            current
        }
    };
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    let observed_revision =
        broker.with_transaction(&db_path, &actor, None, "todo.comment", |conn| {
            ensure_schema(conn)?;
            let mut payload_extra = serde_json::json!({});
            let observed = if let Some(exp) = expected_revision {
                let current_rev: Option<i64> = conn
                    .query_row("SELECT revision FROM tasks WHERE id = ?1", [id], |row| {
                        row.get(0)
                    })
                    .optional()
                    .map_err(error::DecapodError::StorageError)?;
                let Some(observed_rev) = current_rev else {
                    return Err(error::DecapodError::NotFound(format!(
                        "Task {id} not found"
                    )));
                };
                if observed_rev != exp {
                    return Err(error::DecapodError::revision_conflict(
                        id,
                        exp,
                        observed_rev,
                        "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                    ));
                }
                payload_extra = serde_json::json!({ "expected_revision": exp });
                Some(observed_rev)
            } else {
                None
            };
            write_task_comment_event(
                root,
                conn,
                id,
                &actor,
                comment,
                payload_extra,
                &ts,
            )?;
            Ok(observed)
        })?;

    let mut out = serde_json::json!({
        "ts": ts,
        "cmd": "todo.comment",
        "status": "ok",
        "root": root.to_string_lossy(),
        "id": id,
    });
    if let Some(rev) = observed_revision {
        out["revision"] = serde_json::json!(rev);
    }
    Ok(out)
}

pub fn edit_task(
    root: &Path,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    owner: Option<&str>,
    category: Option<&str>,
) -> Result<serde_json::Value, error::DecapodError> {
    edit_task_with_expected_revision(root, id, title, description, owner, category, None)
}

pub fn edit_task_with_expected_revision(
    root: &Path,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    owner: Option<&str>,
    category: Option<&str>,
    expected_revision: Option<i64>,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::edit_task_state(
            &sidecar,
            root,
            id,
            title,
            description,
            owner,
            category,
            expected_revision,
        );
    }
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
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let actor = mutation_actor(None);

    let (changed, new_revision) = with_task_journal(
        &broker,
        &db_path,
        &actor,
        None,
        "todo.edit",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;

            // Validate category if provided
            if let Some(cat) = category
                && !cat.is_empty()
            {
                let valid: bool = conn
                    .query_row("SELECT 1 FROM categories WHERE name = ?", [cat], |_| {
                        Ok(true)
                    })
                    .optional()
                    .map_err(error::DecapodError::StorageError)?
                    .unwrap_or(false);
                if !valid {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unknown category '{cat}'. Run `decapod todo categories` to see valid categories."
                    )));
                }
            }

            // Read authoritative revision inside the same SQLite transaction boundary (#2126).
            let current_rev: Option<i64> = conn
                .query_row("SELECT revision FROM tasks WHERE id = ?1", [id], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(error::DecapodError::StorageError)?;
            let Some(observed_rev) = current_rev else {
                if expected_revision.is_some() {
                    return Err(error::DecapodError::NotFound(format!(
                        "Task {id} not found"
                    )));
                }
                return Ok((0usize, None));
            };
            if let Some(exp) = expected_revision
                && observed_rev != exp
            {
                return Err(error::DecapodError::revision_conflict(
                    id,
                    exp,
                    observed_rev,
                    "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                ));
            }

            // Build update fields and track what changed
            let mut updates = vec![];
            let mut params: Vec<Box<dyn ToSql>> = vec![];

            if let Some(t) = title {
                updates.push("title = ?");
                params.push(Box::new(t.to_string()));
            }

            if let Some(d) = description {
                updates.push("description = ?");
                params.push(Box::new(d.to_string()));
            }

            if let Some(c) = category {
                updates.push("category = ?");
                params.push(Box::new(c.to_string()));
            }

            if updates.is_empty() && owner.is_none() {
                return Ok((0usize, None));
            }

            let changed = if updates.is_empty() {
                conn.execute(
                    "UPDATE tasks SET updated_at = ?, revision = revision + 1 WHERE id = ? AND revision = ?",
                    crate::core::db::params![ts, id, observed_rev],
                )?
            } else {
                // Always update updated_at and enforce revision CAS predicate
                let sql = format!(
                    "UPDATE tasks SET {}, updated_at = ?, revision = revision + 1 WHERE id = ? AND revision = ?",
                    updates.join(", ")
                );
                params.push(Box::new(ts.clone()));
                params.push(Box::new(id.to_string()));
                params.push(Box::new(observed_rev));
                conn.execute(
                    &sql,
                    crate::core::db::params_from_iter(params.iter().map(|p| p.as_ref())),
                )?
            };
            if changed == 0 {
                if let Some(exp) = expected_revision {
                    return Err(error::DecapodError::revision_conflict(
                        id,
                        exp,
                        "concurrent_update",
                        "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                    ));
                }
                return Ok((0usize, None));
            }

            let updated_rev = observed_rev + 1;
            // Create edit event
            let mut payload = serde_json::Map::new();
            if let Some(t) = title {
                payload.insert("title".to_string(), serde_json::json!(t));
            }
            if let Some(d) = description {
                payload.insert("description".to_string(), serde_json::json!(d));
            }
            if let Some(o) = owner {
                payload.insert("owner".to_string(), serde_json::json!(o));
            }
            if let Some(c) = category {
                payload.insert("category".to_string(), serde_json::json!(c));
            }
            if let Some(exp) = expected_revision {
                payload.insert("expected_revision".to_string(), serde_json::json!(exp));
            }
            payload.insert("revision".to_string(), serde_json::json!(updated_rev));

            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "task.edit".to_string(),
                status: "success".to_string(),
                task_id: Some(id.to_string()),
                payload: serde_json::Value::Object(payload),
                actor: actor.clone(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;

            if let Some(o) = owner {
                let owner_list = parse_owners_input(o);
                set_task_owners(root, conn, id, &owner_list, &actor, &ts)?;
            }

            Ok((changed, Some(updated_rev)))
        },
    )?;

    let mut out = serde_json::json!({
        "ts": ts,
        "cmd": "todo.edit",
        "status": if changed > 0 { "ok" } else { "not_found" },
        "root": root.to_string_lossy(),
        "id": id,
    });
    if let Some(rev) = new_revision {
        out["revision"] = serde_json::json!(rev);
    }
    Ok(out)
}

fn cache_put_claim_status(
    db_path: &Path,
    id: &str,
    status: &str,
    assigned_to: &str,
    updated_at: &str,
) {
    let _ = DbBroker::cache_put_json(
        db_path,
        CLAIM_STATUS_CACHE_SCOPE,
        id,
        serde_json::json!({
            "status": status,
            "assigned_to": assigned_to,
            "updated_at": updated_at,
        }),
        CLAIM_STATUS_CACHE_TTL_SECS,
    );
}

fn cache_get_claim_status(db_path: &Path, id: &str) -> Option<(String, String, String)> {
    let value = DbBroker::cache_get_json(db_path, CLAIM_STATUS_CACHE_SCOPE, id)?;
    Some((
        value.get("status")?.as_str()?.to_string(),
        value
            .get("assigned_to")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        value
            .get("updated_at")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    ))
}

fn claim_status(root: &Path, id: &str) -> Result<serde_json::Value, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::claim_status_state(&sidecar, root, id);
    }
    let ts = now_iso();
    let db_path = todo_db_path(root);
    if let Some((status, assigned_to, updated_at)) = cache_get_claim_status(&db_path, id) {
        let exists = !status.is_empty();
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim-status",
            "status": if exists { "ok" } else { "not_found" },
            "source": "cache",
            "root": root.to_string_lossy(),
            "id": id,
            "claim_status": {
                "task_status": status,
                "assigned_to": assigned_to,
                "updated_at": updated_at
            }
        }));
    }

    let broker = DbBroker::new(root);
    let result = if broker.is_cloud() {
        broker.with_conn(&db_path, "decapod", None, "todo.claim.status", |conn| {
            ensure_schema(conn)?;
            let row: Option<(String, String, String)> = conn
                .query_row(
                    "SELECT status, assigned_to, updated_at FROM tasks WHERE id = ?1",
                    crate::core::db::params![id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;
            Ok(row)
        })?
    } else if !db_path.exists() {
        None
    } else {
        crate::core::db::with_local_readonly_bounded(
            &db_path,
            crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
            "todo.claim-status",
            "Retry `decapod todo claim-status --id <id> --format json` once concurrent Local datastore transactions finish.",
            |conn| {
                if !conn.has_table("tasks")? {
                    return Ok(None);
                }
                let row: Option<(String, String, String)> = conn
                    .query_row(
                        "SELECT status, assigned_to, updated_at FROM tasks WHERE id = ?1",
                        crate::core::db::params![id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )
                    .optional()
                    .map_err(error::DecapodError::StorageError)?;
                Ok(row)
            },
        )?
    };
    if let Some((status, assigned_to, updated_at)) = result {
        cache_put_claim_status(&db_path, id, &status, &assigned_to, &updated_at);
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.claim-status",
            "status": "ok",
            "source": "db",
            "root": root.to_string_lossy(),
            "id": id,
            "claim_status": {
                "task_status": status,
                "assigned_to": assigned_to,
                "updated_at": updated_at
            }
        }));
    }

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.claim-status",
        "status": "not_found",
        "source": "db",
        "root": root.to_string_lossy(),
        "id": id
    }))
}

pub fn claim_task(
    root: &Path,
    id: &str,
    agent_id: &str,
    mode: ClaimMode,
) -> Result<serde_json::Value, error::DecapodError> {
    claim_task_with_lease(root, id, agent_id, mode, None, None)
}

/// Exclusive claim with an explicit lease duration and optional intent anchor (Houseboat 2).
pub fn claim_task_with_lease(
    root: &Path,
    id: &str,
    agent_id: &str,
    mode: ClaimMode,
    lease_seconds: Option<u64>,
    intent_anchor: Option<String>,
) -> Result<serde_json::Value, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        return run_cloud_todo_command_with_factory(
            &project_root,
            &TodoCommand::Claim {
                id: id.to_string(),
                agent: Some(agent_id.to_string()),
                mode,
                lease_seconds,
                intent_anchor,
            },
            &cloud,
            &identity,
            &factory,
            None,
            None,
        );
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::claim_task_state(
            &sidecar,
            root,
            id,
            agent_id,
            mode,
            lease_seconds,
            intent_anchor,
        );
    }
    claim_task_with_lease_local(root, id, agent_id, mode, lease_seconds, intent_anchor)
}

const CLAIM_CONFLICT_MAX_CANDIDATES: usize = 5;
const CLAIM_CONFLICT_MAX_RETRY_ATTEMPTS: u32 = 3;

fn find_complementary_claim_candidates(
    conn: &Connection,
    conflicting_id: &str,
    agent_id: &str,
    conflicting_scope: &str,
    now_ts: &str,
    limit: usize,
) -> Result<Vec<JsonValue>, error::DecapodError> {
    let active_claims = list_active_exclusive_claims(conn, now_ts)?;
    let mut stmt = conn
        .prepare(
            "SELECT id, title, scope, category, dir_path, status, COALESCE(depends_on, '')
             FROM tasks
             WHERE status = 'open'
               AND (assigned_to IS NULL OR assigned_to = '')
               AND id != ?1
             ORDER BY id ASC
             LIMIT 32",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([conflicting_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(error::DecapodError::StorageError)?;

    let mut ranked: Vec<(bool, String, JsonValue)> = Vec::new();
    for row in rows {
        let (cand_id, title, scope, category, dir_path, status, depends_on) =
            row.map_err(error::DecapodError::StorageError)?;
        if !depends_on.trim().is_empty() {
            let dep_ready = load_dependency_readiness(conn, &cand_id)?;
            if !dep_ready.is_ready() {
                continue;
            }
        }
        let overlaps = fleet_coord::detect_overlaps(
            &cand_id,
            agent_id,
            &scope,
            &category,
            &dir_path,
            &active_claims,
            now_ts,
        );
        if overlaps.iter().any(|o| o.enforced) {
            continue;
        }
        let disjoint_scope = !fleet_coord::scopes_overlap(conflicting_scope, &scope);
        ranked.push((
            !disjoint_scope, // false (disjoint) sorts before true (overlapping)
            cand_id.clone(),
            serde_json::json!({
                "id": cand_id,
                "title": title,
                "scope": scope,
                "dir_path": dir_path,
                "status": status,
                "disjoint_scope": disjoint_scope,
                "claimable": true,
                "is_reservation": false,
            }),
        ));
    }
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, val)| val)
        .collect())
}

#[derive(Debug, Clone, Serialize)]
struct ComplementaryTodoCandidate {
    id: String,
    title: String,
    scope: String,
    priority: String,
    depends_on: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_task_id: Option<String>,
    claimable_now: bool,
}

#[derive(Debug, Clone, Default)]
struct ExclusiveConflictContext {
    dependencies: Vec<String>,
    blocks: Vec<String>,
    parent_task_id: Option<String>,
    accepted_obligations: Vec<String>,
    complementary_candidates: Vec<ComplementaryTodoCandidate>,
    unclaimed_open_count: u64,
    claimable_unclaimed_count: u64,
}

fn parse_csv_tokens(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn exclusive_claim_conflict_with_context(
    id: &str,
    assignee: &str,
    task_status: &str,
    scope: &str,
    ctx: &ExclusiveConflictContext,
) -> JsonValue {
    let declared_paths = fleet_coord::declared_paths(scope)
        .ok()
        .flatten()
        .unwrap_or_default();
    let recommended_next_action = if ctx.claimable_unclaimed_count > 0 {
        "claim_existing_complementary_todo"
    } else {
        "carve_complementary_slice_or_yield"
    };
    let mut recommended_commands = vec![
        format!("decapod todo get --id {id}"),
        "decapod todo list --status open".to_string(),
    ];
    if let Some(first) = ctx
        .complementary_candidates
        .iter()
        .find(|cand| cand.claimable_now)
    {
        recommended_commands.push(format!("decapod todo claim --id {}", first.id));
    } else {
        recommended_commands.push(format!(
            "decapod todo add \"<complementary slice>\" --parent {id} --scope <disjoint-scope>"
        ));
        recommended_commands.push("decapod todo claim --id <new-task-id>".to_string());
    }

    let retry_policy = serde_json::json!({
        "max_attempts": CLAIM_CONFLICT_MAX_RETRY_ATTEMPTS,
        "advisory_is_not_reservation": true,
        "re_read_canonical_state": true,
        "stop_on_no_progress": true
    });
    serde_json::json!({
        "status": "conflict",
        "mode": "exclusive",
        "conflict_class": "exclusive_task",
        "blocking": true,
        "authority_granted": false,
        "message": format!("Task {id} is already claimed by {assignee}"),
        "resolution": "none",
        "task_id": id,
        "task_status": task_status,
        "assigned_to": assignee,
        "scope": scope,
        "declared_paths": declared_paths,
        "dependencies": ctx.dependencies,
        "blocks": ctx.blocks,
        "parent_task_id": ctx.parent_task_id,
        "accepted_obligations": ctx.accepted_obligations,
        "remediation": {
            "action": "find_complementary_work",
            "fallback_action": "yield_or_wait",
            "recommended_next_action": recommended_next_action,
            "message": format!(
                "Inspect the current owner's scope and accepted outcome with `decapod todo get` (`decapod todo get --id {id}`). Search for an existing relevant unclaimed task with `decapod todo list` (`decapod todo list --status open`) and reuse it instead of duplicating. If none exists, carve out a genuinely useful, less-contending complementary slice within the original human intent (such as a disjoint component, test or documentation contract, or independent sub-obligation—not busywork or filename-only splitting), record its explicit scope, dependencies, and proof requirements via `decapod todo add`, and attempt a new claim through `decapod todo claim`. Re-read canonical state before retrying (advisory snapshots are not reservations), bound retries, do not duplicate or interfere with the owned work, and yield or wait if all remaining necessary work is owned or dependent."
            ),
            "retry_policy": retry_policy,
            "unclaimed_open_count": ctx.unclaimed_open_count,
            "claimable_unclaimed_count": ctx.claimable_unclaimed_count,
            "complementary_candidates": ctx.complementary_candidates,
            "recommended_commands": recommended_commands
        }
    })
}

fn load_exclusive_claim_conflict_context(
    conn: &Connection,
    id: &str,
    assignee: &str,
    task_status: &str,
    scope: &str,
) -> Result<JsonValue, error::DecapodError> {
    let meta: Option<(String, String, Option<String>, String, String)> = conn
        .query_row(
            "SELECT COALESCE(depends_on, ''), COALESCE(blocks, ''), parent_task_id,
                    COALESCE(ref, ''), COALESCE(intent_anchor, '')
             FROM tasks WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;

    let mut ctx = ExclusiveConflictContext::default();
    if let Some((depends_on, blocks, parent_task_id, task_ref, intent_anchor)) = meta {
        ctx.dependencies = parse_csv_tokens(&depends_on);
        ctx.blocks = parse_csv_tokens(&blocks);
        ctx.parent_task_id = parent_task_id.filter(|value| !value.trim().is_empty());
        if !intent_anchor.trim().is_empty() {
            ctx.accepted_obligations.push(intent_anchor);
        }
        if !task_ref.trim().is_empty()
            && !ctx
                .accepted_obligations
                .iter()
                .any(|existing| existing == &task_ref)
        {
            ctx.accepted_obligations.push(task_ref);
        }
    }

    if let Ok(Some(proof_plan)) = conn
        .query_row(
            "SELECT proof_plan FROM task_verification WHERE todo_id = ?1",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        && let Ok(parsed) = serde_json::from_str::<Vec<String>>(&proof_plan)
    {
        for obligation in parsed {
            let trimmed = obligation.trim();
            if !trimmed.is_empty()
                && !ctx
                    .accepted_obligations
                    .iter()
                    .any(|existing| existing == trimmed)
            {
                ctx.accepted_obligations.push(trimmed.to_string());
            }
        }
    }

    let (unclaimed_total, zero_dep_claimable): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN TRIM(COALESCE(depends_on, '')) = '' THEN 1 ELSE 0 END), 0)
             FROM tasks
             WHERE id != ?1 AND status = 'open' AND COALESCE(assigned_to, '') = ''",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap_or((0, 0));
    ctx.unclaimed_open_count = unclaimed_total.max(0) as u64;
    ctx.claimable_unclaimed_count = zero_dep_claimable.max(0) as u64;

    const CLAIM_CONFLICT_SCAN_LIMIT: i64 = 32;
    let parent_match = ctx.parent_task_id.clone().unwrap_or_default();
    let mut stmt = conn
        .prepare(
            "SELECT id, title, COALESCE(scope, 'root'), COALESCE(priority, 'medium'),
                    COALESCE(depends_on, ''), parent_task_id
             FROM tasks
             WHERE id != ?1 AND status = 'open' AND COALESCE(assigned_to, '') = ''
             ORDER BY
               CASE WHEN (?2 != '' AND parent_task_id = ?2) OR parent_task_id = ?1 THEN 0 ELSE 1 END,
               CASE priority
                 WHEN 'critical' THEN 0
                 WHEN 'high' THEN 1
                 WHEN 'medium' THEN 2
                 ELSE 3
               END,
               id ASC
             LIMIT ?3",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map(
            crate::core::db::params![id, parent_match, CLAIM_CONFLICT_SCAN_LIMIT],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .map_err(error::DecapodError::StorageError)?;

    let mut raw_candidates = Vec::new();
    for row in rows {
        raw_candidates.push(row.map_err(error::DecapodError::StorageError)?);
    }
    drop(stmt);

    for (cand_id, title, cand_scope, priority, depends_on, cand_parent) in raw_candidates {
        let parsed_deps = parse_csv_tokens(&depends_on);
        let claimable_now = if depends_on.trim().is_empty() {
            true
        } else {
            let ready = load_dependency_readiness(conn, &cand_id)
                .map(|readiness| readiness.is_ready())
                .unwrap_or(false);
            if ready {
                ctx.claimable_unclaimed_count += 1;
            }
            ready
        };
        if ctx.complementary_candidates.len() < CLAIM_CONFLICT_MAX_CANDIDATES {
            ctx.complementary_candidates
                .push(ComplementaryTodoCandidate {
                    id: cand_id,
                    title,
                    scope: cand_scope,
                    priority,
                    depends_on: parsed_deps,
                    parent_task_id: cand_parent.filter(|value| !value.trim().is_empty()),
                    claimable_now,
                });
        }
    }

    Ok(exclusive_claim_conflict_with_context(
        id,
        assignee,
        task_status,
        scope,
        &ctx,
    ))
}

fn format_claim_conflict_stderr(out: &JsonValue) -> Option<String> {
    if out.get("status").and_then(|v| v.as_str()) != Some("conflict") {
        return None;
    }
    let detail = out.get("result").unwrap_or(out);
    let conflict_class = detail
        .get("conflict_class")
        .and_then(|v| v.as_str())
        .unwrap_or("claim_conflict");
    let task_id = detail
        .get("task_id")
        .or_else(|| out.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("<unknown>");
    let message = detail
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("Task claim conflicted; no mutation authority granted.");
    let mut lines = vec![format!(
        "Claim conflict [{conflict_class}] on {task_id} (authority_granted=false): {message}"
    )];
    if let Some(scope) = detail.get("scope").and_then(|v| v.as_str()) {
        lines.push(format!("  Owner scope: {scope}"));
    }
    if let Some(remediation) = detail.get("remediation") {
        if let Some(next_action) = remediation
            .get("recommended_next_action")
            .and_then(|v| v.as_str())
        {
            lines.push(format!("  Recommended next action: {next_action}"));
        }
        if let Some(candidates) = remediation
            .get("complementary_candidates")
            .and_then(|v| v.as_array())
            .filter(|arr| !arr.is_empty())
        {
            let summary: Vec<String> = candidates
                .iter()
                .filter_map(|cand| {
                    let cid = cand.get("id").and_then(|v| v.as_str())?;
                    let ctitle = cand.get("title").and_then(|v| v.as_str()).unwrap_or("");
                    let ready = cand
                        .get("claimable_now")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    Some(format!(
                        "{cid} ({}) {}",
                        if ready { "claimable" } else { "blocked" },
                        ctitle
                    ))
                })
                .collect();
            if !summary.is_empty() {
                lines.push(format!(
                    "  Unclaimed complementary candidates: {}",
                    summary.join("; ")
                ));
            }
        }
        if let Some(rem_msg) = remediation.get("message").and_then(|v| v.as_str()) {
            lines.push(format!("  Remediation: {rem_msg}"));
        }
    }
    Some(lines.join("\n"))
}

pub(crate) fn claim_task_with_lease_local(
    root: &Path,
    id: &str,
    agent_id: &str,
    mode: ClaimMode,
    lease_seconds: Option<u64>,
    intent_anchor: Option<String>,
) -> Result<serde_json::Value, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let ts = now_iso();
    let now_secs = parse_epoch_z(&ts).unwrap_or_else(now_unix_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let lease_exp = fleet_coord::lease_expires_at(now_secs, lease_secs);
    let explicit_intent = intent_anchor.filter(|s| !s.trim().is_empty());
    let resolved_intent = explicit_intent
        .clone()
        .or_else(|| resolve_default_intent_anchor(root, id))
        .unwrap_or_else(|| fleet_coord::default_intent_anchor(id));
    let broker = DbBroker::new(root).with_caller_agent_id(agent_id);
    let db_path = todo_db_path(root);

    // Snapshot the opt-in before the ownership write transaction so a slow or
    // unavailable config cannot hold its lock. The gate is checked again in
    // the transaction; a later trust-level change can only deny, not widen it.
    let basic_shared_policy = if mode == ClaimMode::Shared {
        let eligible = broker.with_conn(&db_path, "decapod", None, "todo.trust.check", |conn| {
            ensure_schema(conn)?;
            Ok(get_agent_trust_level(conn, agent_id)? == "basic"
                && get_risk_zone_policy(conn, "todo.claim.shared")?
                    .is_some_and(|(level, _)| level == "verified"))
        })?;
        if eligible {
            policy::basic_shared_claim_policy_digest(root)?
        } else {
            None
        }
    } else {
        None
    };

    // Do not short-circuit exclusive conflicts from cache: lease expiry must hit the DB
    // so another agent can reclaim an expired ownership lease.

    let journal_actor = if agent_id.trim().is_empty() {
        "decapod"
    } else {
        agent_id
    };
    let result = with_task_journal(
        &broker,
        &db_path,
        journal_actor,
        None,
        "todo.claim",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            let mut advisory_overlaps = Vec::new();
            touch_agent_presence(conn, agent_id, &ts)?;
            let claim_zone = if mode == ClaimMode::Shared {
                "todo.claim.shared"
            } else {
                "todo.claim.exclusive"
            };
            let basic_shared_policy_used = enforce_operation_policy(
                root,
                conn,
                claim_zone,
                agent_id,
                id,
                basic_shared_policy.as_deref(),
            )?;

            // status, assigned_to, category, scope, dir_path, lease_expires_at, lease_generation, intent_anchor
            struct ClaimLeaseRow {
                status: String,
                assigned_to: String,
                category: String,
                scope: String,
                dir_path: String,
                existing_lease: Option<String>,
                lease_generation: u32,
                existing_intent_anchor: String,
            }
            let current: Option<ClaimLeaseRow> = conn
                .query_row(
                    "SELECT status, assigned_to, category, scope, dir_path, lease_expires_at,
                        COALESCE(lease_generation, 0), COALESCE(intent_anchor, '')
                 FROM tasks WHERE id = ?",
                    [id],
                    |row| {
                        Ok(ClaimLeaseRow {
                            status: row.get(0)?,
                            assigned_to: row.get(1)?,
                            category: row.get(2)?,
                            scope: row.get(3)?,
                            dir_path: row.get(4)?,
                            existing_lease: row.get(5)?,
                            lease_generation: row.get::<_, i64>(6).unwrap_or(0) as u32,
                            existing_intent_anchor: row.get(7)?,
                        })
                    },
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            let mut reclaimed_from: Option<String> = None;
            let dependency_readiness;
            let prior_generation = current
                .as_ref()
                .map(|row| row.lease_generation)
                .unwrap_or(0);
            let effective_intent = if explicit_intent.is_none()
                && current.as_ref().is_some_and(|row| {
                    row.assigned_to == agent_id && !row.existing_intent_anchor.trim().is_empty()
                }) {
                current
                    .as_ref()
                    .map(|row| row.existing_intent_anchor.clone())
                    .unwrap_or_else(|| resolved_intent.clone())
            } else {
                resolved_intent.clone()
            };

            match current {
                None => {
                    return Ok(serde_json::json!({
                        "status": "not_found",
                        "message": format!("Task {} not found", id)
                    }));
                }
                Some(row) => {
                    let ClaimLeaseRow {
                        status,
                        assigned_to,
                        category,
                        scope,
                        dir_path,
                        existing_lease,
                        lease_generation: _,
                        existing_intent_anchor: _,
                    } = row;
                    if basic_shared_policy_used
                        && (assigned_to.is_empty() || assigned_to == agent_id)
                    {
                        return Err(error::DecapodError::ValidationError(
                            "Basic-trust shared claims require an existing different primary owner"
                                .into(),
                        ));
                    }
                    if status == "done" || status == "archived" {
                        return Ok(serde_json::json!({
                            "status": "error",
                            "message": format!("Task {} is already {}", id, status)
                        }));
                    }
                    dependency_readiness = load_dependency_readiness(conn, id)?;
                    if !dependency_readiness.is_ready() {
                        let resolution = if dependency_readiness.state
                            == fleet_coord::DependencyReadinessState::Cycle
                        {
                            "repair_dependency_graph"
                        } else {
                            "satisfy_dependencies"
                        };
                        return Ok(serde_json::json!({
                            "status": "conflict",
                            "mode": format!("{mode:?}").to_lowercase(),
                            "resolution": resolution,
                            "message": format!(
                                "Task {id} dependencies are not proof-ready; resolve the typed blockers before claiming"
                            ),
                            "dependency_readiness": dependency_readiness
                        }));
                    }
                    if !assigned_to.is_empty() && assigned_to != agent_id {
                        let is_unknown_assignee =
                            authoring::is_missing_or_unknown_actor(&assigned_to);
                        if mode == ClaimMode::Shared {
                            if is_unknown_assignee {
                                return Ok(serde_json::json!({
                                    "status": "conflict",
                                    "mode": "shared",
                                    "message": format!("Task {} is currently claimed by '{}'; claim it exclusively with an explicit DECAPOD_AGENT_ID before adding shared owners", id, assigned_to),
                                    "resolution": "claim_exclusive_as_real_actor",
                                    "assigned_to": assigned_to
                                }));
                            }
                            let claim_id = upsert_task_owner(conn, id, agent_id, "secondary", &ts)?;
                            write_ownership_claim_event(
                                root,
                                conn,
                                &OwnershipClaimRecord {
                                    task_id: id,
                                    agent_id,
                                    claim_type: "secondary",
                                    claim_id: &claim_id,
                                    actor: agent_id,
                                    ts: &ts,
                                },
                            )?;
                            sync_legacy_owner_column(conn, id)?;
                            if basic_shared_policy_used {
                                let config_digest =
                                    basic_shared_policy.as_deref().expect("policy was checked");
                                record_basic_shared_claim_policy_use(
                                    conn,
                                    id,
                                    agent_id,
                                    &assigned_to,
                                    config_digest,
                                    &ts,
                                )?;
                            }
                            conn.execute("UPDATE tasks SET revision = revision + 1, updated_at = ?1 WHERE id = ?2", crate::core::db::params![ts, id])?;
                            return Ok(serde_json::json!({
                                "status": "ok",
                                "mode": "shared",
                                "message": format!("Task {} is assigned to {}; added {} as secondary owner", id, assigned_to, agent_id),
                                "assigned_to": assigned_to,
                                "claim_id": claim_id,
                                "dependency_readiness": dependency_readiness
                            }));
                        }

                        let unknown_recoverable = is_unknown_assignee
                            && !authoring::has_real_actor_checkout_custody(conn, id)?
                            && !has_other_real_primary_owner(conn, id, agent_id)?;
                        let lease_expired =
                            fleet_coord::lease_allows_reclaim(existing_lease.as_deref(), &ts);
                        let agent_stale =
                            is_agent_stale(conn, &assigned_to, &ts, AGENT_EVICT_TIMEOUT_SECS)?;
                        if unknown_recoverable {
                            force_release_assignment(
                                conn,
                                id,
                                &assigned_to,
                                agent_id,
                                &ts,
                                "unknown_actor_adopted",
                            )?;
                            reclaimed_from = Some(assigned_to);
                        } else if !is_unknown_assignee && (lease_expired || agent_stale) {
                            force_release_assignment(
                                conn,
                                id,
                                &assigned_to,
                                agent_id,
                                &ts,
                                if lease_expired {
                                    "lease_expired"
                                } else {
                                    "agent_stale"
                                },
                            )?;
                            reclaimed_from = Some(assigned_to);
                        } else {
                            let mut conflict = load_exclusive_claim_conflict_context(
                                conn,
                                id,
                                &assigned_to,
                                &status,
                                &scope,
                            )?;
                            conflict["lease_expires_at"] = serde_json::json!(existing_lease);
                            conflict["lease_state"] = serde_json::json!("active");
                            conflict["dependency_readiness"] =
                                serde_json::json!(dependency_readiness);
                            conflict["complementary_candidates"] =
                                serde_json::json!(find_complementary_claim_candidates(
                                    conn, id, agent_id, &scope, &ts, 5
                                )?);
                            return Ok(conflict);
                        }
                    }

                    if mode == ClaimMode::Exclusive {
                        let active = list_active_exclusive_claims(conn, &ts)?;
                        let overlaps = fleet_coord::detect_overlaps(
                            id, agent_id, &scope, &category, &dir_path, &active, &ts,
                        );
                        let blocking: Vec<_> =
                            overlaps.iter().filter(|o| o.enforced).cloned().collect();
                        if !blocking.is_empty() {
                            let complementary = find_complementary_claim_candidates(
                                conn, id, agent_id, &scope, &ts, 5,
                            )?;
                            return Ok(serde_json::json!({
                                "status": "conflict",
                                "mode": "exclusive",
                                "conflict_class": "shared_resource",
                                "blocking": true,
                                "authority_granted": false,
                                "predicate": "resource_reservation",
                                "affected_operation": "shared_resource_mutation",
                                "authoring_permission": "isolated_source_authoring_unaffected",
                                "integration_readiness": "requires_shared_resource_custody",
                                "resolution": "wait_for_resource_custody",
                                "message": format!(
                                    "Task {} conflicts with {} enforced shared resource claim(s)",
                                    id,
                                    blocking.len()
                                ),
                                "overlap": true,
                                "overlaps": blocking,
                                "complementary_candidates": complementary
                            }));
                        }
                        advisory_overlaps = overlaps;
                    }
                }
            }

            // Claim the task atomically to avoid read-then-write races across agents.
            let reclaimed = reclaimed_from.is_some();
            let generation = fleet_coord::next_lease_generation(prior_generation, reclaimed);
            let lifecycle = if reclaimed {
                LeaseLifecycle::Reclaimed
            } else {
                LeaseLifecycle::Claimed
            };
            if mode == ClaimMode::Exclusive {
                let changed = conn
                    .execute(
                        "UPDATE tasks
                     SET assigned_to = ?1, assigned_at = ?2, updated_at = ?2, lease_expires_at = ?3,
                         lease_generation = ?4, lease_lifecycle = ?5, intent_anchor = ?6,
                         revision = revision + 1
                     WHERE id = ?7
                       AND status NOT IN ('done', 'archived')
                       AND (assigned_to = '' OR assigned_to = ?1)",
                        crate::core::db::params![
                            agent_id,
                            ts,
                            lease_exp,
                            generation as i64,
                            lifecycle.as_str(),
                            effective_intent,
                            id
                        ],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                if changed == 0 {
                    let current: Option<(String, String, String)> = conn
                        .query_row(
                            "SELECT status, assigned_to, scope FROM tasks WHERE id = ?1",
                            crate::core::db::params![id],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                        .optional()
                        .map_err(error::DecapodError::StorageError)?;
                    return Ok(match current {
                        None => serde_json::json!({
                            "status": "not_found",
                            "message": format!("Task {} not found", id)
                        }),
                        Some((status, _, _)) if status == "done" || status == "archived" => {
                            serde_json::json!({
                                "status": "error",
                                "message": format!("Task {} is already {}", id, status)
                            })
                        }
                        Some((status, assignee, scope)) => {
                            let mut conflict = load_exclusive_claim_conflict_context(
                                conn, id, &assignee, &status, &scope,
                            )?;
                            conflict["complementary_candidates"] =
                                serde_json::json!(find_complementary_claim_candidates(
                                    conn,
                                    id,
                                    agent_id,
                                    &scope,
                                    &ts,
                                    CLAIM_CONFLICT_MAX_CANDIDATES
                                )?);
                            conflict
                        }
                    });
                }
            } else {
                conn.execute(
                "UPDATE tasks SET assigned_to = ?, assigned_at = ?, updated_at = ?, revision = revision + 1 WHERE id = ?",
                [agent_id, &ts, &ts, id],
            )
            .map_err(error::DecapodError::StorageError)?;
            }

            let claim_id = upsert_task_owner(conn, id, agent_id, "primary", &ts)?;
            write_ownership_claim_event(
                root,
                conn,
                &OwnershipClaimRecord {
                    task_id: id,
                    agent_id,
                    claim_type: "primary",
                    claim_id: &claim_id,
                    actor: agent_id,
                    ts: &ts,
                },
            )?;
            sync_legacy_owner_column(conn, id)?;

            // Create claim event
            let mut payload = serde_json::json!({
                "assigned_to": agent_id,
                "mode": format!("{mode:?}").to_lowercase(),
            });
            if mode == ClaimMode::Exclusive {
                payload["lease_expires_at"] = serde_json::json!(lease_exp);
                payload["lease_seconds"] = serde_json::json!(lease_secs);
                payload["lease_generation"] = serde_json::json!(generation);
                payload["lease_lifecycle"] = serde_json::json!(lifecycle.as_str());
                payload["intent_anchor"] = serde_json::json!(effective_intent);
                crate::core::effective_grant::reserve_delegation_budget_on_conn(
                    conn,
                    &ts,
                    agent_id,
                    id,
                    i64::from(generation),
                    None,
                    None,
                )?;
            }
            payload["dependency_readiness"] = serde_json::json!(dependency_readiness.clone());
            if let Some(prev) = reclaimed_from.as_ref() {
                payload["reclaimed_from"] = serde_json::json!(prev);
            }
            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "task.claim".to_string(),
                status: "success".to_string(),
                task_id: Some(id.to_string()),
                payload,
                actor: agent_id.to_string(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;

            let mut ok = serde_json::json!({
                "status": "ok",
                "mode": format!("{mode:?}").to_lowercase(),
                "message": format!("Task {} claimed by {}", id, agent_id),
                "claim_id": claim_id,
                "assigned_to": agent_id,
                "dependency_readiness": dependency_readiness
            });
            if mode == ClaimMode::Exclusive {
                ok["lease_expires_at"] = serde_json::json!(lease_exp);
                ok["lease_seconds"] = serde_json::json!(lease_secs);
                ok["lease_state"] = serde_json::json!("active");
                ok["lease_generation"] = serde_json::json!(generation);
                ok["lease_lifecycle"] = serde_json::json!(lifecycle.as_str());
                ok["intent_anchor"] = serde_json::json!(resolved_intent);
            }
            if let Some(prev) = reclaimed_from {
                ok["reclaimed_from"] = serde_json::json!(prev);
                ok["resolution"] = serde_json::json!("reclaimed");
            }
            if !advisory_overlaps.is_empty() {
                ok["advisory_overlaps"] = serde_json::json!(advisory_overlaps);
                ok["overlap_class"] = serde_json::json!("advisory_overlap");
                ok["blocking"] = serde_json::json!(false);
                ok["authority_granted"] = serde_json::json!(true);
                ok["integration_readiness"] =
                    serde_json::json!("combined_candidate_reconciliation_required");
            } else {
                ok["blocking"] = serde_json::json!(false);
                ok["authority_granted"] = serde_json::json!(true);
                ok["integration_readiness"] = serde_json::json!("validation_required");
            }
            ok["authoring_permission"] =
                serde_json::json!("permitted_after_isolated_workspace_bind");
            ok["authoring_state"] = serde_json::json!("custody_pending");
            ok["authoring_isolation"] = serde_json::json!("custody_acquired_workspace_unproven");
            Ok(ok)
        },
    )?;

    if result.get("status").and_then(|v| v.as_str()) == Some("ok") {
        let assigned_to = result
            .get("assigned_to")
            .and_then(|v| v.as_str())
            .unwrap_or(agent_id);
        cache_put_claim_status(&db_path, id, "open", assigned_to, &ts);
    } else if result.get("status").and_then(|v| v.as_str()) == Some("conflict") {
        let assigned_to = result
            .get("assigned_to")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !assigned_to.is_empty() {
            cache_put_claim_status(&db_path, id, "open", assigned_to, &ts);
        }
    }

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.claim",
        "status": result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": result,
    }))
}

fn has_other_real_primary_owner(
    conn: &Connection,
    task_id: &str,
    claiming_agent: &str,
) -> Result<bool, error::DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT agent_id FROM task_owners
             WHERE task_id = ?1 AND claim_type = 'primary'
             LIMIT 65",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([task_id], |r| r.get::<_, String>(0))
        .map_err(error::DecapodError::StorageError)?;
    for row in rows {
        let owner = row.map_err(error::DecapodError::StorageError)?;
        if owner != claiming_agent && !authoring::is_missing_or_unknown_actor(&owner) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn force_release_assignment(
    conn: &Connection,
    task_id: &str,
    previous_agent: &str,
    actor: &str,
    ts: &str,
    reason: &str,
) -> Result<(), error::DecapodError> {
    let lifecycle = if reason == "lease_expired" {
        LeaseLifecycle::Expired
    } else {
        LeaseLifecycle::Released
    };
    conn.execute(
        "UPDATE tasks
         SET assigned_to = '', assigned_at = NULL, lease_expires_at = NULL,
             lease_lifecycle = ?1, updated_at = ?2, revision = revision + 1
         WHERE id = ?3",
        crate::core::db::params![lifecycle.as_str(), ts, task_id],
    )
    .map_err(error::DecapodError::StorageError)?;
    conn.execute(
        "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
        crate::core::db::params![task_id, previous_agent],
    )
    .map_err(error::DecapodError::StorageError)?;
    authoring::retire_task_bindings_on_conn(conn, task_id, actor, reason, ts)?;
    let ev = TodoEvent {
        ts: ts.to_string(),
        event_id: crate::core::ulid::new_ulid(),
        event_type: "task.release".to_string(),
        status: "success".to_string(),
        task_id: Some(task_id.to_string()),
        payload: serde_json::json!({
            "previous_assignee": previous_agent,
            "reason": reason,
            "auto": true,
            "lease_lifecycle": lifecycle.as_str()
        }),
        actor: actor.to_string(),
    };
    append_event(conn, &ev)?;
    insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
    Ok(())
}

fn resolve_default_intent_anchor(root: &Path, task_id: &str) -> Option<String> {
    // Prefer an active trajectory intent when it is bound to this task.
    let project_root = crate::core::store::find_decapod_project_root(root)
        .or_else(|_| {
            std::env::current_dir()
                .map_err(error::DecapodError::IoError)
                .and_then(|cwd| crate::core::store::find_decapod_project_root(&cwd))
        })
        .ok()?;
    let trajectory = crate::core::trajectory::load_trajectory_cookie(&project_root)
        .ok()
        .flatten()?;
    if trajectory.task_id.as_deref() == Some(task_id)
        && let Some(intent) = trajectory.intent_id.filter(|s| !s.is_empty())
    {
        return Some(intent);
    }
    None
}

fn list_active_exclusive_claims(
    conn: &Connection,
    now_ts: &str,
) -> Result<Vec<ActiveClaimView>, error::DecapodError> {
    let mut stmt = conn
        .prepare(
            "SELECT id, assigned_to, scope, category, dir_path, lease_expires_at, assigned_at,
                    COALESCE(lease_generation, 0), COALESCE(lease_lifecycle, ''),
                    COALESCE(intent_anchor, '')
             FROM tasks
             WHERE status NOT IN ('done', 'archived')
               AND (
                 (assigned_to IS NOT NULL AND assigned_to != '')
                 OR COALESCE(lease_lifecycle, '') IN ('yielded', 'expired', 'released')
               )",
        )
        .map_err(error::DecapodError::StorageError)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1).unwrap_or_default(),
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, i64>(7).unwrap_or(0) as u32,
                row.get::<_, String>(8).unwrap_or_default(),
                row.get::<_, String>(9).unwrap_or_default(),
            ))
        })
        .map_err(error::DecapodError::StorageError)?;

    let mut out = Vec::new();
    for row in rows {
        let (
            task_id,
            agent_id,
            scope,
            category,
            dir_path,
            lease_expires_at,
            assigned_at,
            lease_generation,
            lifecycle_raw,
            intent_anchor,
        ) = row.map_err(error::DecapodError::StorageError)?;
        let lease_state = fleet_coord::lease_state(lease_expires_at.as_deref(), now_ts);
        let lease_lifecycle = LeaseLifecycle::parse(Some(&lifecycle_raw));
        let dependency_readiness = load_dependency_readiness(conn, &task_id)?;
        out.push(ActiveClaimView {
            task_id,
            agent_id,
            scope,
            category,
            dir_path,
            lease_expires_at,
            lease_state,
            assigned_at,
            lease_generation,
            lease_lifecycle,
            intent_anchor,
            capacity_units: 1,
            dependency_readiness,
        });
    }
    Ok(out)
}

fn heartbeat_claim_lease(
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    expected_generation: Option<i64>,
) -> Result<JsonValue, error::DecapodError> {
    heartbeat_claim_lease_at(
        root,
        id,
        agent_id,
        lease_seconds,
        expected_generation,
        &now_iso(),
    )
}

pub(crate) fn heartbeat_claim_lease_at(
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    expected_generation: Option<i64>,
    now_ts: &str,
) -> Result<JsonValue, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) || agent_id != crate::current_agent_id() {
        return Err(authoring::authoring_actor_required_error());
    }
    heartbeat_claim_lease_for_authenticated_actor_at(
        root,
        id,
        agent_id,
        lease_seconds,
        expected_generation,
        now_ts,
    )
}

fn heartbeat_claim_lease_for_authenticated_actor_at(
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    expected_generation: Option<i64>,
    now_ts: &str,
) -> Result<JsonValue, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let broker = DbBroker::new(root).with_caller_agent_id(agent_id);
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::heartbeat_claim_lease_state(
            &sidecar,
            id,
            agent_id,
            lease_seconds,
            expected_generation,
            now_ts,
        );
    }
    if broker.is_cloud() {
        return cloud_heartbeat_or_renew_lease(
            root,
            id,
            agent_id,
            lease_seconds,
            expected_generation,
            true,
        );
    }
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let ts = now_ts.to_owned();
    let now = parse_epoch_z(&ts).ok_or_else(|| {
        error::DecapodError::ValidationError(
            "LEASE_HEARTBEAT_STALE: invalid authoritative clock timestamp".into(),
        )
    })?;
    with_task_journal(
        &broker,
        &todo_db_path(root),
        agent_id,
        None,
        "todo.heartbeat",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            enforce_operation_policy(root, conn, "todo.claim.exclusive", agent_id, id, None)?;
            type HeartbeatTaskRow = (String, Option<String>, Option<String>, i64, Option<String>);
            let row: Option<HeartbeatTaskRow> = conn
                .query_row(
                    "SELECT status, assigned_to, lease_expires_at, COALESCE(lease_generation, 0), lease_lifecycle FROM tasks WHERE id = ?1",
                    [id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .optional()?;
            let stale = || {
                error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: heartbeat requires the requesting agent's active exclusive claim at the expected generation".into()
            )
            };
            let (status, holder, previous, generation, lifecycle) = row.ok_or_else(stale)?;
            let previous_secs = previous
                .as_deref()
                .and_then(fleet_coord::parse_epoch_z)
                .ok_or_else(stale)?;
            if !matches!(status.as_str(), "open" | "in_progress")
                || holder.as_deref() != Some(agent_id)
                || generation <= 0
                || expected_generation.is_some_and(|expected| expected != generation)
                || !LeaseLifecycle::parse(lifecycle.as_deref()).holds_exclusive_custody()
                || previous_secs <= now
            {
                return Err(stale());
            }
            let extended = now.saturating_add(lease_secs) > previous_secs;
            let expires_at = if extended {
                let expires_at = fleet_coord::lease_expires_at(now, lease_secs);
                conn.execute(
                    "UPDATE tasks SET lease_expires_at = ?1 WHERE id = ?2",
                    crate::core::db::params![expires_at, id],
                )?;
                let event = TodoEvent {
                    ts: ts.clone(),
                    event_id: crate::core::ulid::new_ulid(),
                    event_type: "task.lease_heartbeat".to_string(),
                    status: "success".to_string(),
                    task_id: Some(id.to_owned()),
                    payload: serde_json::json!({
                        "previous_lease_expires_at": previous,
                        "lease_expires_at": expires_at,
                        "lease_generation": generation,
                    }),
                    actor: agent_id.to_owned(),
                };
                append_event(conn, &event)?;
                insert_event(conn, &event)?;
                expires_at
            } else {
                previous.ok_or_else(stale)?
            };
            Ok(serde_json::json!({
                "ts": ts, "cmd": "todo.heartbeat", "status": "ok", "id": id,
                "result": {"lease_expires_at": expires_at, "lease_generation": generation, "extended": extended },
            }))
        },
    )
}

pub fn renew_claim_lease(
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
) -> Result<serde_json::Value, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::renew_claim_lease_state(&sidecar, root, id, agent_id, lease_seconds);
    }
    let ts = now_iso();
    let now_secs = parse_epoch_z(&ts).unwrap_or_else(now_unix_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);
    let lease_exp = fleet_coord::lease_expires_at(now_secs, lease_secs);
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    let journal_actor = if agent_id.trim().is_empty() {
        "decapod"
    } else {
        agent_id
    };
    let result = with_task_journal(
        &broker,
        &db_path,
        journal_actor,
        None,
        "todo.renew",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            touch_agent_presence(conn, agent_id, &ts)?;
            enforce_operation_policy(root, conn, "todo.claim.exclusive", agent_id, id, None)?;

            let current: Option<(String, String, Option<String>, u32, String)> = conn
                .query_row(
                    "SELECT status, assigned_to, lease_expires_at, COALESCE(lease_generation, 0),
                        COALESCE(lease_lifecycle, '')
                 FROM tasks WHERE id = ?",
                    [id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get::<_, i64>(3).unwrap_or(0) as u32,
                            row.get::<_, String>(4).unwrap_or_default(),
                        ))
                    },
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            match current {
                None => Ok(serde_json::json!({
                    "status": "not_found",
                    "message": format!("Task {} not found", id)
                })),
                Some((status, assigned_to, prev_lease, prev_gen, prev_lifecycle)) => {
                    if status == "done" || status == "archived" {
                        return Ok(serde_json::json!({
                            "status": "error",
                            "message": format!("Task {} is already {}", id, status)
                        }));
                    }
                    if assigned_to != agent_id {
                        return Ok(serde_json::json!({
                            "status": "conflict",
                            "message": format!(
                                "Task {} is claimed by '{}'; only the primary assignee may renew",
                                id, assigned_to
                            ),
                            "assigned_to": assigned_to,
                            "lease_expires_at": prev_lease
                        }));
                    }
                    let lifecycle = LeaseLifecycle::parse(Some(&prev_lifecycle));
                    if matches!(
                        lifecycle,
                        LeaseLifecycle::Yielded
                            | LeaseLifecycle::Expired
                            | LeaseLifecycle::Released
                    ) {
                        return Ok(serde_json::json!({
                            "status": "conflict",
                            "message": format!(
                                "Task {} lease lifecycle '{}' cannot be extended; reclaim or claim again",
                                id, lifecycle.as_str()
                            ),
                            "lease_lifecycle": lifecycle.as_str()
                        }));
                    }
                    if fleet_coord::lease_allows_reclaim(prev_lease.as_deref(), &ts) {
                        return Ok(serde_json::json!({
                            "status": "conflict",
                            "message": format!(
                                "Task {} lease has expired; reclaim with todo claim instead of renew",
                                id
                            ),
                            "lease_state": "expired",
                            "lease_expires_at": prev_lease
                        }));
                    }
                    let generation = fleet_coord::extended_generation(prev_gen);
                    conn.execute(
                        "UPDATE tasks
                     SET lease_expires_at = ?1, lease_generation = ?2, lease_lifecycle = ?3,
                         updated_at = ?4, revision = revision + 1
                     WHERE id = ?5",
                        crate::core::db::params![
                            lease_exp,
                            generation as i64,
                            LeaseLifecycle::Extended.as_str(),
                            ts,
                            id
                        ],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                    authoring::renew_task_binding_on_conn(
                        conn,
                        id,
                        agent_id,
                        prev_gen as i64,
                        generation as i64,
                        &ts,
                    )?;
                    let ev = TodoEvent {
                        ts: ts.clone(),
                        event_id: crate::core::ulid::new_ulid(),
                        event_type: "task.lease_renew".to_string(),
                        status: "success".to_string(),
                        task_id: Some(id.to_string()),
                        payload: serde_json::json!({
                            "lease_expires_at": lease_exp,
                            "lease_seconds": lease_secs,
                            "previous_lease_expires_at": prev_lease,
                            "lease_generation": generation,
                            "lease_lifecycle": "extended"
                        }),
                        actor: agent_id.to_string(),
                    };
                    append_event(conn, &ev)?;
                    insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
                    Ok(serde_json::json!({
                        "status": "ok",
                        "message": format!("Lease for task {} renewed by {}", id, agent_id),
                        "lease_expires_at": lease_exp,
                        "lease_seconds": lease_secs,
                        "lease_state": "active",
                        "lease_generation": generation,
                        "lease_lifecycle": "extended",
                        "assigned_to": agent_id
                    }))
                }
            }
        },
    )?;

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.renew",
        "status": result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": result,
    }))
}

pub fn yield_claim_lease(
    root: &Path,
    id: &str,
    agent_id: &str,
    reason: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::yield_claim_lease_state(&sidecar, root, id, agent_id, reason);
    }
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    let journal_actor = if agent_id.trim().is_empty() {
        "decapod"
    } else {
        agent_id
    };
    let result = with_task_journal(
        &broker,
        &db_path,
        journal_actor,
        None,
        "todo.yield",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            touch_agent_presence(conn, agent_id, &ts)?;
            enforce_operation_policy(root, conn, "todo.claim.exclusive", agent_id, id, None)?;

            let current: Option<(String, String, u32, String, String)> = conn
                .query_row(
                    "SELECT status, assigned_to, COALESCE(lease_generation, 0),
                        COALESCE(lease_lifecycle, ''), COALESCE(intent_anchor, '')
                 FROM tasks WHERE id = ?",
                    [id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get::<_, i64>(2).unwrap_or(0) as u32,
                            row.get::<_, String>(3).unwrap_or_default(),
                            row.get::<_, String>(4).unwrap_or_default(),
                        ))
                    },
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            match current {
                None => Ok(serde_json::json!({
                    "status": "not_found",
                    "message": format!("Task {} not found", id)
                })),
                Some((status, assigned_to, generation, _lifecycle, intent_anchor)) => {
                    if status == "done" || status == "archived" {
                        return Ok(serde_json::json!({
                            "status": "error",
                            "message": format!("Task {} is already {}", id, status)
                        }));
                    }
                    if assigned_to != agent_id {
                        return Ok(serde_json::json!({
                            "status": "conflict",
                            "message": format!(
                                "Task {} is claimed by '{}'; only the primary assignee may yield",
                                id, assigned_to
                            ),
                            "assigned_to": assigned_to
                        }));
                    }
                    conn.execute(
                        "UPDATE tasks
                     SET assigned_to = '', assigned_at = NULL, lease_expires_at = NULL,
                         lease_lifecycle = ?1, updated_at = ?2, revision = revision + 1
                     WHERE id = ?3",
                        crate::core::db::params![LeaseLifecycle::Yielded.as_str(), ts, id],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                    conn.execute(
                        "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                        crate::core::db::params![id, agent_id],
                    )
                    .map_err(error::DecapodError::StorageError)?;
                    authoring::retire_task_bindings_on_conn(conn, id, agent_id, "task.yield", &ts)?;
                    let reason = if reason.trim().is_empty() {
                        "yielded"
                    } else {
                        reason
                    };
                    let ev = TodoEvent {
                        ts: ts.clone(),
                        event_id: crate::core::ulid::new_ulid(),
                        event_type: "task.yield".to_string(),
                        status: "success".to_string(),
                        task_id: Some(id.to_string()),
                        payload: serde_json::json!({
                            "previous_assignee": agent_id,
                            "reason": reason,
                            "lease_generation": generation,
                            "lease_lifecycle": "yielded",
                            "intent_anchor": intent_anchor
                        }),
                        actor: agent_id.to_string(),
                    };
                    append_event(conn, &ev)?;
                    insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;
                    Ok(serde_json::json!({
                        "status": "ok",
                        "message": format!("Lease for task {} yielded by {}", id, agent_id),
                        "lease_lifecycle": "yielded",
                        "lease_generation": generation,
                        "intent_anchor": intent_anchor,
                        "previous_assignee": agent_id
                    }))
                }
            }
        },
    )?;

    if result.get("status").and_then(|v| v.as_str()) == Some("ok") {
        let _ = DbBroker::cache_invalidate_key(&db_path, CLAIM_STATUS_CACHE_SCOPE, id);
    }

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.yield",
        "status": result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": result,
    }))
}

fn project_root_for_verification(store_root: &Path) -> std::path::PathBuf {
    let data_name = store_root.file_name().and_then(|name| name.to_str());
    let parent_name = store_root
        .parent()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str());
    if data_name == Some("data") && parent_name == Some(".decapod") {
        store_root
            .parent()
            .and_then(|path| path.parent())
            .unwrap_or(store_root)
            .to_path_buf()
    } else {
        store_root.to_path_buf()
    }
}

fn exclusive_lease_proof_gate_on_conn(
    conn: &Connection,
    root: &Path,
    task_id: &str,
) -> Result<Option<serde_json::Value>, error::DecapodError> {
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT COALESCE(assigned_to, ''), COALESCE(lease_lifecycle, ''), revision
                 FROM tasks WHERE id = ?",
            [task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    let Some((assigned_to, lifecycle_raw, revision)) = row else {
        return Ok(None);
    };
    let lifecycle = LeaseLifecycle::parse(Some(&lifecycle_raw));
    if !fleet_coord::exclusive_lease_requires_proof(lifecycle, !assigned_to.is_empty()) {
        return Ok(None);
    }
    let verification: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT last_verified_status, verification_artifacts FROM task_verification WHERE todo_id = ?",
            [task_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(error::DecapodError::StorageError)?;
    let (verified, artifacts_raw) = verification.unwrap_or_default();
    let artifacts = artifacts_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<JsonValue>(raw).ok());
    let effective =
        effective_verification_status(verified.as_deref(), artifacts.as_ref(), task_id, revision);
    let passed = effective.is_some_and(|status| {
        matches!(
            status.to_ascii_lowercase().as_str(),
            "pass" | "passed" | "verified"
        )
    });
    if passed {
        let project = project_root_for_verification(root);
        if project.join(".git").exists() {
            let judgment = crate::core::governed_transition::judge_stored_verification(
                &project,
                verified.as_deref().unwrap_or(""),
                artifacts.as_ref().unwrap_or(&JsonValue::Null),
            );
            match judgment {
                Ok(crate::core::governed_transition::ProofJudgment::Proven) => return Ok(None),
                Ok(judgment) => {
                    return Ok(Some(serde_json::json!({
                        "ts": now_iso(),
                        "cmd": "todo.done",
                        "status": "conflict",
                        "root": root.to_string_lossy(),
                        "id": task_id,
                        "result": {
                            "status": "conflict",
                            "resolution": "proof_not_reconstructed",
                            "message": format!(
                                "Task {task_id} verification row is not independent proof ({})",
                                judgment.as_str()
                            ),
                            "judgment": judgment.as_str()
                        }
                    })));
                }
                Err(_) => {
                    return Ok(Some(serde_json::json!({
                        "ts": now_iso(),
                        "cmd": "todo.done",
                        "status": "conflict",
                        "root": root.to_string_lossy(),
                        "id": task_id,
                        "result": {
                            "status": "conflict",
                            "resolution": "proof_unknown",
                            "message": format!("Task {task_id} canonical state could not be resolved"),
                            "judgment": "unknown"
                        }
                    })));
                }
            }
        }
        return Ok(None);
    }
    let requires_delegated_grant =
        crate::core::effective_grant::task_requires_delegated_grant_on_conn(conn, task_id)?;
    let message = if requires_delegated_grant {
        format!(
            "Task {task_id} holds an exclusive lease ({}) on a scoped or delegated task; complete with --validated after proof while holding custody (yielding the lease denies plain completion)",
            lifecycle.as_str()
        )
    } else {
        format!(
            "Task {task_id} holds an exclusive lease ({}); complete with --validated after proof, or yield the lease first",
            lifecycle.as_str()
        )
    };
    Ok(Some(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.done",
        "status": "conflict",
        "root": root.to_string_lossy(),
        "id": task_id,
        "result": {
            "status": "conflict",
            "resolution": "proof_required",
            "message": message,
            "lease_lifecycle": lifecycle.as_str(),
            "assigned_to": assigned_to,
            "last_verified_status": effective
        }
    })))
}

fn map_todo_done_grant_denial(task_id: &str, error: error::DecapodError) -> error::DecapodError {
    match error {
        error::DecapodError::ValidationError(reason)
        | error::DecapodError::PolicyDenied(reason) => {
            let detail = if reason.starts_with("GRANT_CUSTODY_NOT_HELD:")
                || reason.starts_with("GRANT_LEASE_UNSPECIFIED:")
                || reason.starts_with("GRANT_LEASE_EXPIRED:")
            {
                format!(
                    "{reason}; scoped or delegated tasks require active exclusive custody to complete — reclaim custody with `decapod todo claim --id {task_id}` and complete with `decapod todo done --id {task_id} --validated` after proof (or `decapod todo done --id {task_id} --validated --commit <sha>` for historical proof)"
                )
            } else {
                reason
            };
            error::DecapodError::MutationRejectedBeforeWrite(detail)
        }
        other => other,
    }
}

#[cfg(test)]
fn dependency_completion_gate(
    root: &Path,
    task_id: &str,
) -> Result<Option<serde_json::Value>, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        let expected_repo = crate::core::validation_history::canonical_repository_identity_opt(
            &crate::core::state_runtime::project_root_from_store_root(root),
        );
        let readiness = todo_state::dependency_readiness_state_for_repo(
            &sidecar,
            expected_repo.as_deref(),
            task_id,
        )?;
        if readiness.is_ready() {
            return Ok(None);
        }
        let resolution = if readiness.state == fleet_coord::DependencyReadinessState::Cycle {
            "repair_dependency_graph"
        } else {
            "satisfy_dependencies"
        };
        return Ok(Some(serde_json::json!({
            "ts": now_iso(),
            "cmd": "todo.done",
            "status": "conflict",
            "root": root.to_string_lossy(),
            "id": task_id,
            "result": {
                "status": "conflict",
                "resolution": resolution,
                "message": format!(
                    "Task {task_id} cannot complete until every dependency is complete with passing proof"
                ),
                "dependency_readiness": readiness
            }
        })));
    }
    let broker = DbBroker::new(root);
    broker.with_conn(
        &todo_db_path(root),
        "decapod",
        None,
        "todo.done.dependency_gate",
        |conn| {
            ensure_schema(conn)?;
            dependency_completion_gate_on_conn(conn, root, task_id)
        },
    )
}

pub(crate) fn dependency_completion_gate_on_conn(
    conn: &Connection,
    root: &Path,
    task_id: &str,
) -> Result<Option<serde_json::Value>, error::DecapodError> {
    let readiness = load_dependency_readiness(conn, task_id)?;
    if readiness.is_ready() {
        return Ok(None);
    }
    let resolution = if readiness.state == fleet_coord::DependencyReadinessState::Cycle {
        "repair_dependency_graph"
    } else {
        "satisfy_dependencies"
    };
    Ok(Some(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.done",
        "status": "conflict",
        "root": root.to_string_lossy(),
        "id": task_id,
        "result": {
            "status": "conflict",
            "resolution": resolution,
            "message": format!(
                "Task {task_id} cannot complete until every dependency is complete with passing proof"
            ),
            "dependency_readiness": readiness
        }
    })))
}

pub fn fleet_health(
    root: &Path,
    agent_filter: Option<&str>,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::fleet_health_state(&sidecar, root, agent_filter);
    }
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    let projection = broker.with_conn(&db_path, "decapod", None, "todo.fleet", |conn| {
        ensure_schema(conn)?;
        let mut claims = list_active_exclusive_claims(conn, &ts)?;
        if let Some(agent) = agent_filter {
            claims.retain(|c| c.agent_id == agent);
        }
        Ok(fleet_coord::project_fleet_health(claims, &ts))
    })?;

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.fleet",
        "status": "ok",
        "root": root.to_string_lossy(),
        "fleet": projection,
    }))
}

/// Transfer exclusive custody between agents with a lease-graph generation bump
/// (Houseboat wave 4). Preserves intent anchor, re-issues the exclusive lease,
/// and fails closed on dependency/proof readiness and scope overlap.
pub fn handoff_task(
    store: &Store,
    id: &str,
    to: &str,
    from: Option<&str>,
    summary: &str,
    lease_seconds: Option<u64>,
) -> Result<serde_json::Value, error::DecapodError> {
    // Capture the request caller before entering broker callbacks. --from is
    // an optimistic ownership precondition, never an identity credential.
    let actor = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
    handoff_task_as(store, id, to, from, summary, lease_seconds, &actor)
}

/// Explicit-caller form for trusted in-process callers. The caller must supply
/// its own request identity, not the previous owner's identity.
pub fn handoff_task_as(
    store: &Store,
    id: &str,
    to: &str,
    from: Option<&str>,
    summary: &str,
    lease_seconds: Option<u64>,
    acting_agent: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let outcome = (|| {
        if acting_agent.trim().is_empty() || acting_agent == "unknown" {
            return Err(error::DecapodError::ValidationError(
                "HANDOFF_CALLER_MISSING: use the actual active caller identity; --from only asserts the previous owner".to_string(),
            ));
        }
        if let Some(sidecar) = todo_state::state_runtime(&store.root)? {
            return todo_state::handoff_task_state(
                &sidecar,
                &store.root,
                id,
                to,
                from,
                summary,
                lease_seconds,
                acting_agent,
            );
        }
        let project_root =
            project_root_from_store_root(&store.root).unwrap_or_else(|_| store.root.to_path_buf());
        crate::core::effective_grant::enforce_task_operation_if_delegated(
            &project_root,
            &store.root,
            "todo.handoff",
            acting_agent,
            id,
            Some(to),
            &[],
        )?;
        handoff_task_impl(store, id, to, from, summary, lease_seconds, acting_agent)
    })();
    match outcome {
        Ok(mut output) => {
            if output["status"] != "ok" {
                output["recovery"] = handoff_recovery_diagnostic(
                    id,
                    to,
                    from,
                    acting_agent,
                    output["result"]["message"]
                        .as_str()
                        .unwrap_or("handoff did not complete"),
                );
            }
            Ok(output)
        }
        Err(error::DecapodError::ValidationError(reason)) => {
            let mut recovery = handoff_recovery_diagnostic(id, to, from, acting_agent, &reason);
            if DbBroker::new(&store.root).is_sqlite()
                && let Ok(Some((owner, generation))) = handoff_snapshot(&store.root, id)
            {
                let target = handoff_approval_target(id, &owner, to, generation);
                recovery["expected_generation"] = serde_json::json!(generation);
                recovery["approval_target"] = serde_json::json!(target);
                recovery["evaluate_argv"] = serde_json::json!([
                    "decapod",
                    "govern",
                    "policy",
                    "eval",
                    "--command",
                    "todo.handoff",
                    "--path",
                    target
                ]);
            }
            Err(error::DecapodError::ValidationError(format!(
                "{reason}\nHANDOFF_RECOVERY: {recovery}"
            )))
        }
        Err(other) => {
            let recovery = handoff_recovery_diagnostic(
                id,
                to,
                from,
                acting_agent,
                "handoff execution failed; preserve the original error below",
            );
            Err(emit_handoff_failure_context(
                other,
                &recovery,
                &mut std::io::stderr(),
            ))
        }
    }
}

fn emit_handoff_failure_context(
    original: error::DecapodError,
    recovery: &serde_json::Value,
    output: &mut impl std::io::Write,
) -> error::DecapodError {
    // Diagnostic delivery is best effort; never replace the original failure
    // kind/cause (even if stderr itself is unavailable).
    let _ = writeln!(output, "HANDOFF_RECOVERY: {recovery}");
    original
}

#[cfg(test)]
mod handoff_failure_context_tests {
    use super::*;

    #[test]
    fn io_failure_keeps_its_type_and_emits_inspect_before_retry() {
        let recovery = handoff_recovery_diagnostic(
            "task",
            "receiver",
            Some("owner"),
            "caller",
            "execution failed",
        );
        let mut output = Vec::new();
        let original = error::DecapodError::IoError(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "original IO failure",
        ));
        let returned = emit_handoff_failure_context(original, &recovery, &mut output);
        let error::DecapodError::IoError(cause) = returned else {
            panic!("original error classification changed")
        };
        assert_eq!(cause.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(cause.to_string(), "original IO failure");
        let text = String::from_utf8(output).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(text.strip_prefix("HANDOFF_RECOVERY: ").unwrap().trim()).unwrap();
        assert!(
            value["next_action"]
                .as_str()
                .unwrap()
                .contains("before any retry")
        );
        assert!(
            value["next_action"]
                .as_str()
                .unwrap()
                .contains("committed transfer")
        );
        assert!(value.get("approve_argv").is_none());
    }

    #[test]
    fn diagnostic_write_failure_preserves_original_error() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let original = error::DecapodError::IoError(std::io::ErrorKind::PermissionDenied.into());
        let returned = emit_handoff_failure_context(original, &serde_json::json!({}), &mut Broken);
        let error::DecapodError::IoError(cause) = returned else {
            panic!("original error classification changed")
        };
        assert_eq!(cause.kind(), std::io::ErrorKind::PermissionDenied);
    }
}

fn handoff_recovery_diagnostic(
    id: &str,
    to: &str,
    from: Option<&str>,
    actor: &str,
    reason: &str,
) -> serde_json::Value {
    serde_json::json!({
        "schema_version": "decapod.todo.handoff-recovery.v1",
        "reason": reason,
        "task_id": id,
        "actor": actor,
        "expected_owner": from,
        "receiver": to,
        "executor": "agent_or_harness",
        "inspect_argv": ["decapod", "todo", "get", "--id", id],
        "evaluate_argv": ["decapod", "govern", "policy", "eval", "--command", "todo.handoff", "--path", id],
        "next_action": "Agent/harness: inspect current ownership and history before any retry; a reconciliation failure may follow a committed transfer. Retain your established actual caller identity, never impersonate the owner or self-promote trust. Evaluate the exact task policy. If approval is required, obtain the human decision through conversation, then record its bounded exact-task approval through the authorized harness; never manufacture approval. Retry only after resolving the reported precondition and confirming current custody. Users execute only decapod init; do not ask a human to run recovery commands."
    })
}

/// Versioned exact recovery intent, interpreted only by Decapod's local policy.
/// It conveys no Supabase authority and is not an approval itself.
pub fn handoff_approval_target(id: &str, owner: &str, receiver: &str, generation: u32) -> String {
    use sha2::{Digest, Sha256};
    let intent =
        serde_json::json!(["decapod.handoff.v1", id, owner, receiver, generation]).to_string();
    format!(
        "{id}:handoff:v1:{generation}:{:x}",
        Sha256::digest(intent.as_bytes())
    )
}

fn handoff_snapshot(root: &Path, id: &str) -> Result<Option<(String, u32)>, error::DecapodError> {
    let path = todo_db_path(root);
    if !path.exists() {
        return Ok(None);
    }
    let conn =
        crate::core::db::db_connect_for_validate(path.to_str().ok_or_else(|| {
            error::DecapodError::ValidationError("invalid task store path".into())
        })?)?;
    Ok(conn
        .query_row(
            "SELECT assigned_to,COALESCE(lease_generation,0) FROM tasks WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32)),
        )
        .optional()?)
}

fn handoff_task_impl(
    store: &Store,
    id: &str,
    to: &str,
    from: Option<&str>,
    summary: &str,
    lease_seconds: Option<u64>,
    acting_agent: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    if acting_agent.trim().is_empty() || acting_agent == "unknown" {
        return Err(error::DecapodError::ValidationError(
            "HANDOFF_CALLER_MISSING: use the actual active caller identity; --from only asserts the previous owner".to_string(),
        ));
    }
    let root = &store.root;
    if DbBroker::new(root).is_cloud() {
        return cloud_handoff_task(root, id, to, from, summary, lease_seconds, acting_agent);
    }
    let expected = handoff_snapshot(root, id)?;
    let target = expected
        .as_ref()
        .filter(|(owner, _)| !owner.is_empty() && owner != acting_agent)
        .map(|(owner, generation)| handoff_approval_target(id, owner, to, *generation))
        .unwrap_or_else(|| id.to_owned());
    let broker = DbBroker::new(root).with_target(&target);
    let db_path = todo_db_path(root);
    let ts = now_iso();
    let now_secs = parse_epoch_z(&ts).unwrap_or_else(now_unix_secs);
    let lease_secs = lease_seconds
        .unwrap_or(DEFAULT_CLAIM_LEASE_SECS)
        .clamp(1, MAX_CLAIM_LEASE_SECS);

    if to.trim().is_empty() {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.handoff",
            "status": "error",
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "error",
                "message": "handoff requires a non-empty --to agent id"
            },
            "event_id": null,
            "reconcile": { "status": "skipped", "reason": "invalid_to" }
        }));
    }
    if from.is_some_and(|agent| agent == to) {
        return Ok(serde_json::json!({
            "ts": ts,
            "cmd": "todo.handoff",
            "status": "error",
            "root": root.to_string_lossy(),
            "id": id,
            "result": {
                "status": "error",
                "message": format!("handoff from and to must differ; both are '{to}'")
            },
            "event_id": null,
            "reconcile": { "status": "skipped", "reason": "same_agent" }
        }));
    }

    let result = with_task_journal(
        &broker,
        &db_path,
        acting_agent,
        None,
        "todo.handoff",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            enforce_operation_policy(root, conn, "todo.handoff", acting_agent, &target, None)?;
            touch_agent_presence(conn, to, &ts)?;

            struct HandoffRow {
                status: String,
                assigned_to: String,
                category: String,
                scope: String,
                dir_path: String,
                lease_generation: u32,
                lease_lifecycle: String,
                intent_anchor: String,
            }

            let current: Option<HandoffRow> = conn
                .query_row(
                    "SELECT status, assigned_to, category, scope, dir_path,
                        COALESCE(lease_generation, 0),
                        COALESCE(lease_lifecycle, ''),
                        COALESCE(intent_anchor, '')
                 FROM tasks WHERE id = ?",
                    [id],
                    |row| {
                        Ok(HandoffRow {
                            status: row.get(0)?,
                            assigned_to: row.get(1)?,
                            category: row.get(2)?,
                            scope: row.get(3)?,
                            dir_path: row.get(4)?,
                            lease_generation: row.get::<_, i64>(5).unwrap_or(0) as u32,
                            lease_lifecycle: row.get::<_, String>(6).unwrap_or_default(),
                            intent_anchor: row.get::<_, String>(7).unwrap_or_default(),
                        })
                    },
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            let Some(row) = current else {
                return Ok((
                    serde_json::json!({
                        "status": "not_found",
                        "message": format!("Task {} not found", id)
                    }),
                    String::new(),
                ));
            };
            if expected.as_ref() != Some(&(row.assigned_to.clone(), row.lease_generation)) {
                return Err(error::DecapodError::ValidationError("HANDOFF_CUSTODY_CHANGED: expected owner/generation changed; inspect before requesting new approval".into()));
            }
            if row.status == "done" || row.status == "archived" {
                return Ok((
                    serde_json::json!({
                        "status": "error",
                        "message": format!("Task {} is already {}", id, row.status)
                    }),
                    String::new(),
                ));
            }
            if let Some(expected_from) = from
                && !row.assigned_to.is_empty()
                && row.assigned_to != expected_from
            {
                return Ok((
                    serde_json::json!({
                        "status": "error",
                        "message": format!(
                            "Task {} assigned_to is {}, expected {}",
                            id, row.assigned_to, expected_from
                        ),
                        "assigned_to": row.assigned_to
                    }),
                    String::new(),
                ));
            }
            if !row.assigned_to.is_empty() && row.assigned_to == to {
                return Ok((
                    serde_json::json!({
                        "status": "error",
                        "message": format!("Task {id} is already assigned to {to}"),
                        "assigned_to": to
                    }),
                    String::new(),
                ));
            }

            // A caller recovering somebody else's custody must name the old
            // owner and supply fresh, exact-target authority. No --from value
            // promotes caller trust, and a general command approval is not enough.
            let recovery = !row.assigned_to.is_empty() && row.assigned_to != acting_agent;
            let recovery_approval_ids = if recovery {
                if from != Some(row.assigned_to.as_str()) {
                    return Err(error::DecapodError::ValidationError(
                        "HANDOFF_RECOVERY_OWNER_REQUIRED: pass --from with the recorded owner; retain your actual caller identity".into(),
                    ));
                }
                let ids = policy::exact_target_approval_ids_on_conn(conn, "todo.handoff", &target)?;
                if ids.is_empty() {
                    return Err(error::DecapodError::ValidationError(format!(
                        "HANDOFF_RECOVERY_APPROVAL_REQUIRED: recovery requires a bounded exact owner/generation/receiver approval; run decapod govern policy eval --command todo.handoff --path {target}"
                    )));
                }
                ids
            } else {
                Vec::new()
            };

            // Fail closed on dependency/proof readiness, same contract as exclusive claim.
            let dependency_readiness = load_dependency_readiness(conn, id)?;
            if !dependency_readiness.is_ready() {
                let resolution =
                    if dependency_readiness.state == fleet_coord::DependencyReadinessState::Cycle {
                        "repair_dependency_graph"
                    } else {
                        "satisfy_dependencies"
                    };
                return Ok((
                    serde_json::json!({
                        "status": "conflict",
                        "resolution": resolution,
                        "message": format!(
                            "Task {id} dependencies are not proof-ready; resolve blockers before handoff"
                        ),
                        "dependency_readiness": dependency_readiness
                    }),
                    String::new(),
                ));
            }

            // Receiver must not collide with other exclusive claims (self is excluded).
            let active = list_active_exclusive_claims(conn, &ts)?;
            let overlaps = fleet_coord::detect_overlaps(
                id,
                to,
                &row.scope,
                &row.category,
                &row.dir_path,
                &active,
                &ts,
            );
            let blocking: Vec<_> = overlaps
                .iter()
                .filter(|overlap| overlap.enforced)
                .cloned()
                .collect::<Vec<_>>();
            if !blocking.is_empty() {
                return Ok((
                    serde_json::json!({
                        "status": "conflict",
                        "conflict_class": "shared_resource",
                        "blocking": true,
                        "authority_granted": false,
                        "predicate": "resource_reservation",
                        "affected_operation": "shared_resource_mutation",
                        "authoring_permission": "isolated_source_authoring_unaffected",
                        "integration_readiness": "requires_shared_resource_custody",
                        "resolution": "wait_for_resource_custody",
                        "message": format!(
                            "Task {id} handoff to {to} conflicts with {} enforced shared resource claim(s)",
                            blocking.len()
                        ),
                        "overlap": true,
                        "overlaps": blocking
                    }),
                    String::new(),
                ));
            }
            let handoff_advisory = overlaps;

            let previous = if row.assigned_to.is_empty() {
                from.unwrap_or("unassigned").to_string()
            } else {
                row.assigned_to.clone()
            };
            let prior_lifecycle = LeaseLifecycle::parse(Some(&row.lease_lifecycle));
            let intent_anchor = if row.intent_anchor.trim().is_empty() {
                resolve_default_intent_anchor(root, id)
                    .unwrap_or_else(|| fleet_coord::default_intent_anchor(id))
            } else {
                row.intent_anchor.clone()
            };
            let transfer = fleet_coord::plan_handoff_lease_transfer(
                &previous,
                to,
                row.lease_generation,
                prior_lifecycle,
                &intent_anchor,
                now_secs,
                lease_secs,
            );

            // Drop prior primary owner before installing the receiver as primary.
            if !previous.is_empty() && previous != "unassigned" {
                conn.execute(
                    "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                    crate::core::db::params![id, previous],
                )
                .map_err(error::DecapodError::StorageError)?;
            }

            let changed = conn
                .execute(
                    "UPDATE tasks
             SET assigned_to = ?1, assigned_at = ?2, updated_at = ?2,
                 lease_expires_at = ?3, lease_generation = ?4,
                 lease_lifecycle = ?5, intent_anchor = ?6,
                 revision = revision + 1
             WHERE id = ?7 AND assigned_to = ?8 AND COALESCE(lease_generation,0) = ?9",
                    crate::core::db::params![
                        to,
                        ts,
                        transfer.lease_expires_at,
                        transfer.next_generation as i64,
                        transfer.next_lifecycle.as_str(),
                        transfer.intent_anchor,
                        id,
                        row.assigned_to,
                        row.lease_generation
                    ],
                )
                .map_err(error::DecapodError::StorageError)?;

            if changed != 1 {
                return Err(error::DecapodError::ValidationError(
                    "HANDOFF_CUSTODY_CHANGED: no ownership or success event committed".into(),
                ));
            }

            // Consume recovery authority only inside the successful custody
            // transaction; errors roll back both task state and consumption.
            for approval_id in &recovery_approval_ids {
                conn.execute(
                    "DELETE FROM approvals WHERE approval_id = ?1",
                    [approval_id],
                )?;
            }

            let claim_id = upsert_task_owner(conn, id, to, "primary", &ts)?;
            sync_legacy_owner_column(conn, id)?;
            authoring::retire_task_bindings_on_conn(conn, id, acting_agent, "task.handoff", &ts)?;

            let event_id = crate::core::ulid::new_ulid();
            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: event_id.clone(),
                event_type: "task.handoff".to_string(),
                status: "success".to_string(),
                task_id: Some(id.to_string()),
                payload: serde_json::json!({
                    "actor": acting_agent,
                    "recovery": recovery,
                    "consumed_approval_ids": recovery_approval_ids,
                    "from": previous,
                    "to": to,
                    "summary": summary,
                    "prior_lease_generation": transfer.prior_generation,
                    "lease_generation": transfer.next_generation,
                    "prior_lease_lifecycle": transfer.prior_lifecycle.as_str(),
                    "lease_lifecycle": transfer.next_lifecycle.as_str(),
                    "intent_anchor": transfer.intent_anchor,
                    "lease_expires_at": transfer.lease_expires_at,
                    "lease_seconds": transfer.lease_seconds,
                    "claim_id": claim_id,
                    "dependency_readiness": dependency_readiness,
                }),
                actor: acting_agent.to_string(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;

            let authoring_isolation = "custody_acquired_workspace_unproven";
            Ok((
                serde_json::json!({
                    "status": "ok",
                    "message": format!("Task {} handed off to {}", id, to),
                    "actor": acting_agent,
                    "recovery": recovery,
                    "consumed_approval_ids": recovery_approval_ids,
                    "from": previous,
                    "to": to,
                    "claim_id": claim_id,
                    "prior_lease_generation": transfer.prior_generation,
                    "lease_generation": transfer.next_generation,
                    "prior_lease_lifecycle": transfer.prior_lifecycle.as_str(),
                    "lease_lifecycle": transfer.next_lifecycle.as_str(),
                    "intent_anchor": transfer.intent_anchor,
                    "lease_expires_at": transfer.lease_expires_at,
                    "lease_seconds": transfer.lease_seconds,
                    "lease_state": "active",
                    "dependency_readiness": dependency_readiness,
                    "advisory_overlaps": handoff_advisory,
                    "authoring_permission": "permitted_after_isolated_workspace_bind",
                    "integration_readiness": if handoff_advisory.is_empty() {
                        "validation_required"
                    } else {
                        "combined_candidate_reconciliation_required"
                    },
                    "authoring_isolation": authoring_isolation
                }),
                event_id,
            ))
        },
    )?;

    let (status_result, event_id): (serde_json::Value, String) = result;
    if status_result
        .get("status")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s == "ok")
    {
        let db_path = todo_db_path(root);
        cache_put_claim_status(&db_path, id, "open", to, &ts);
    }
    let mut reconcile_result = serde_json::json!({
        "status": "skipped",
        "reason": "handoff_not_ok"
    });
    if status_result
        .get("status")
        .and_then(|v| v.as_str())
        .is_some_and(|s| s == "ok")
    {
        let knowledge_id = format!("H_{}", crate::core::ulid::new_ulid());
        let title = format!("Task handoff {id}");
        let previous = status_result["from"].as_str().unwrap_or("unassigned");
        let content =
            format!("Handoff by {acting_agent} from {previous} to {to}. Summary: {summary}");
        let provenance = format!("event:{event_id}");
        if let Err(e) = knowledge::add_knowledge(
            store,
            knowledge::AddKnowledgeParams {
                id: &knowledge_id,
                title: &title,
                content: &content,
                provenance: &provenance,
                claim_id: None,
                merge_key: None,
                conflict_policy: knowledge::KnowledgeConflictPolicy::Merge,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
        ) {
            eprintln!(
                "warning: failed to persist handoff knowledge '{}' for task '{}': {e}",
                knowledge_id, id
            );
        }

        // Attempt cross-branch reconciliation: commit current changes and mirror to target agent branch.
        let repo_root = root
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| root.clone());
        reconcile_result = reconcile_commit_to_agent_branch(&repo_root, id, to, summary)?;
    }

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.handoff",
        "status": status_result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": status_result,
        "event_id": if event_id.is_empty() { None::<String> } else { Some(event_id) },
        "reconcile": reconcile_result,
    }))
}

fn add_task_owner(
    root: &Path,
    task_id: &str,
    agent_id: &str,
    claim_type: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let actor = mutation_actor(None);

    with_task_journal(
        &broker,
        &db_path,
        &actor,
        None,
        "todo.add_owner",
        TaskJournalSelection::Ids(vec![task_id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;

            // Verify task exists
            let exists: bool = conn
                .query_row("SELECT 1 FROM tasks WHERE id = ?", [task_id], |_| Ok(true))
                .unwrap_or(false);

            if !exists {
                return Ok(serde_json::json!({
                    "status": "not_found",
                    "message": format!("Task {} not found", task_id)
                }));
            }

            // Check for conflict - primary owner already exists
            if claim_type == "primary" {
                let existing_primary: Option<String> = conn
                .query_row(
                    "SELECT agent_id FROM task_owners WHERE task_id = ? AND claim_type = 'primary'",
                    [task_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(error::DecapodError::StorageError)?;

                if let Some(primary_agent) = existing_primary
                    && primary_agent != agent_id
                {
                    return Ok(serde_json::json!({
                        "status": "conflict",
                        "message": "Task already has a primary owner. Use 'secondary' or resolve conflict."
                    }));
                }
            }

            let claim_id = upsert_task_owner(conn, task_id, agent_id, claim_type, &ts)?;
            conn.execute(
                "UPDATE tasks SET revision = revision + 1, updated_at = ?1 WHERE id = ?2",
                crate::core::db::params![ts, task_id],
            )?;
            write_ownership_claim_event(
                root,
                conn,
                &OwnershipClaimRecord {
                    task_id,
                    agent_id,
                    claim_type,
                    claim_id: &claim_id,
                    actor: &actor,
                    ts: &ts,
                },
            )?;

            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.add_owner",
                "status": "ok",
                "root": root.to_string_lossy(),
                "task_id": task_id,
                "agent_id": agent_id,
                "claim_type": claim_type,
                "claim_id": claim_id,
            }))
        },
    )
}

fn remove_task_owner(
    root: &Path,
    task_id: &str,
    agent_id: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    let actor = mutation_actor(None);

    with_task_journal(
        &broker,
        &db_path,
        &actor,
        None,
        "todo.remove_owner",
        TaskJournalSelection::Ids(vec![task_id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;

            let deleted = conn.execute(
                "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                crate::core::db::params![task_id, agent_id],
            )?;

            if deleted == 0 {
                return Ok(serde_json::json!({
                    "status": "not_found",
                    "message": format!("Owner {} not found for task {}", agent_id, task_id)
                }));
            }

            conn.execute(
                "UPDATE tasks SET revision = revision + 1, updated_at = ?1 WHERE id = ?2",
                crate::core::db::params![ts, task_id],
            )?;

            // Log ownership release event
            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "ownership.release".to_string(),
                status: "success".to_string(),
                task_id: Some(task_id.to_string()),
                payload: serde_json::json!({
                    "agent_id": agent_id,
                }),
                actor: actor.clone(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev)?;
            sync_legacy_owner_column(conn, task_id)?;

            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.remove_owner",
                "status": "ok",
                "root": root.to_string_lossy(),
                "task_id": task_id,
                "agent_id": agent_id,
            }))
        },
    )
}

fn list_task_owners(
    root: &Path,
    task_id: &str,
) -> Result<Vec<serde_json::Value>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.list_owners", |conn| {
        ensure_schema(conn)?;
        let owners = fetch_task_owners(conn, task_id)?;
        Ok(owners
            .into_iter()
            .map(|owner| {
                serde_json::json!({
                    "agent_id": owner.agent_id,
                    "claim_type": owner.claim_type,
                    "claimed_at": owner.claimed_at,
                })
            })
            .collect())
    })
}

fn register_agent_expertise(
    root: &Path,
    agent_id: &str,
    category: &str,
    level: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_transaction(
        &db_path,
        "decapod",
        None,
        "todo.register_expertise",
        |conn| {
            ensure_schema(conn)?;
            ensure_agent_row(conn, agent_id, &ts)?;

            let mut entries = load_agent_expertise_entries(conn, agent_id)?;
            if let Some(existing) = entries.iter_mut().find(|e| e.category == category) {
                existing.level = level.to_string();
                existing.updated_at = ts.clone();
            } else {
                entries.push(AgentExpertiseEntry {
                    id: crate::core::ulid::new_ulid(),
                    category: category.to_string(),
                    level: level.to_string(),
                    claimed_at: ts.clone(),
                    updated_at: ts.clone(),
                });
            }
            save_agent_expertise_entries(conn, agent_id, &entries, &ts)?;

            // Log expertise event
            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "agent.expertise".to_string(),
                status: "success".to_string(),
                task_id: None,
                payload: serde_json::json!({
                    "agent_id": agent_id,
                    "category": category,
                    "expertise_level": level,
                }),
                actor: "decapod".to_string(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev)?;

            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.register_expertise",
                "status": "ok",
                "root": root.to_string_lossy(),
                "agent_id": agent_id,
                "category": category,
                "expertise_level": level,
            }))
        },
    )
}

fn list_agent_expertise(
    root: &Path,
    agent_filter: Option<&str>,
    category_filter: Option<&str>,
) -> Result<Vec<serde_json::Value>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.expertise", |conn| {
        ensure_schema(conn)?;

        let mut agent_ids: Vec<String> = Vec::new();
        if let Some(agent) = agent_filter {
            agent_ids.push(agent.to_string());
        } else {
            let mut stmt = conn
                .prepare("SELECT agent_id FROM agents ORDER BY agent_id")
                .map_err(error::DecapodError::StorageError)?;
            agent_ids = stmt
                .query_map([], |row| row.get(0))
                .map_err(error::DecapodError::StorageError)?
                .filter_map(|r| r.ok())
                .collect();
        }

        let mut expertise = Vec::new();
        for agent_id in agent_ids {
            let entries = load_agent_expertise_entries(conn, &agent_id)?;
            for entry in entries {
                if category_filter.is_some_and(|cat| entry.category != cat) {
                    continue;
                }
                expertise.push(serde_json::json!({
                    "agent_id": agent_id,
                    "category": entry.category,
                    "expertise_level": entry.level,
                    "claimed_at": entry.claimed_at,
                    "updated_at": entry.updated_at,
                }));
            }
        }
        expertise.sort_by(|a, b| {
            let aa = a.get("agent_id").and_then(|v| v.as_str()).unwrap_or("");
            let ba = b.get("agent_id").and_then(|v| v.as_str()).unwrap_or("");
            let ac = a.get("category").and_then(|v| v.as_str()).unwrap_or("");
            let bc = b.get("category").and_then(|v| v.as_str()).unwrap_or("");
            (aa, ac).cmp(&(ba, bc))
        });

        Ok(expertise)
    })
}

fn release_task_local(root: &Path, id: &str) -> Result<serde_json::Value, error::DecapodError> {
    release_task_as_actor_local(root, id, &mutation_actor(None))
}

#[allow(clippy::too_many_arguments)]
fn delegate_task_local(
    root: &Path,
    workspace_root: &Path,
    parent: &str,
    child: Option<&str>,
    recipient: Option<&str>,
    allow: &[String],
    deny: &[String],
    ops: &[String],
    resource: Option<&str>,
    budget_total: Option<u64>,
    budget_child: Option<u64>,
    depth: Option<u32>,
) -> Result<serde_json::Value, error::DecapodError> {
    let actor = crate::current_agent_id();
    if authoring::is_missing_or_unknown_actor(&actor) {
        return Err(authoring::authoring_actor_required_error());
    }
    for raw in allow.iter().chain(deny.iter()) {
        crate::core::effective_grant::PathPattern::parse(raw)
            .map_err(|r| error::DecapodError::ValidationError(r.summary()))?;
    }
    if let Some(rec) = recipient
        && authoring::is_missing_or_unknown_actor(rec)
    {
        return Err(error::DecapodError::ValidationError(format!(
            "GRANT_ACTOR_SPOOFING: invalid delegation recipient '{rec}'"
        )));
    }
    let ts = now_iso();
    let main_root = crate::core::workspace::get_main_repo_root(workspace_root)
        .unwrap_or_else(|_| workspace_root.to_path_buf());
    let policy_revision = crate::core::db_maintenance::resolve_repository_policy(&main_root)
        .map(|(_, _, rev, _)| rev)
        .unwrap_or_else(|_| "local".to_string());
    let record = crate::core::effective_grant::DelegationPolicyRecord {
        parent_task_id: parent.to_string(),
        child_task_id: child.map(str::to_string),
        grantor_actor: actor.clone(),
        recipient_actor: recipient.map(str::to_string),
        allowed_paths: allow.to_vec(),
        denied_paths: deny.to_vec(),
        allowed_operations: if ops.is_empty() {
            None
        } else {
            Some(ops.to_vec())
        },
        max_total_budget_units: budget_total,
        max_child_budget_units: budget_child,
        max_delegation_depth: depth,
        resource_scope: resource.map(str::to_string),
        policy_revision,
        expires_at_epoch_s: None,
    };

    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);
    with_task_journal(
        &broker,
        &db_path,
        &actor,
        None,
        "todo.delegate",
        TaskJournalSelection::Ids(vec![parent.to_string()]),
        |conn| {
            ensure_schema(conn)?;
            if let Some(cid) = child {
                let child_parent: Option<Option<String>> = conn
                    .query_row(
                        "SELECT parent_task_id FROM tasks WHERE id = ?1",
                        [cid],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(error::DecapodError::StorageError)?;
                match child_parent {
                    None => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "Child task '{cid}' not found"
                        )));
                    }
                    Some(Some(existing_parent)) if existing_parent != parent => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "Task '{cid}' belongs to parent '{existing_parent}', not '{parent}'"
                        )));
                    }
                    Some(None) => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "Task '{cid}' is a root task without parent '{parent}'"
                        )));
                    }
                    Some(Some(_)) => {}
                }
            }
            let event_id = crate::core::effective_grant::record_delegation_policy_on_conn(
                conn, &ts, &actor, &record,
            )?;
            Ok(serde_json::json!({
                "ts": ts,
                "cmd": "todo.delegate",
                "status": "ok",
                "root": root.to_string_lossy(),
                "event_id": event_id,
                "parent": parent,
                "child": child,
                "policy": record,
            }))
        },
    )
}

pub fn release_task_as_actor(
    root: &Path,
    id: &str,
    actor: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        return run_cloud_todo_command_with_factory(
            &project_root,
            &TodoCommand::Release { id: id.to_string() },
            &cloud,
            &identity,
            &factory,
            None,
            None,
        );
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::release_task_state(&sidecar, root, id, actor);
    }
    release_task_as_actor_local(root, id, actor)
}

pub(crate) fn release_task_as_actor_local(
    root: &Path,
    id: &str,
    actor: &str,
) -> Result<serde_json::Value, error::DecapodError> {
    let ts = now_iso();
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    let result = with_task_journal(
        &broker,
        &db_path,
        actor,
        None,
        "todo.release",
        TaskJournalSelection::Ids(vec![id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;

            // Check if task exists
            let exists: Option<String> = conn
                .query_row("SELECT assigned_to FROM tasks WHERE id = ?", [id], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(error::DecapodError::StorageError)?;

            if exists.is_none() {
                return Ok(serde_json::json!({
                    "status": "not_found",
                    "message": format!("Task {} not found", id)
                }));
            }

            let Some(previous_assignee) = exists else {
                unreachable!("checked task existence above");
            };

            // An unclaimed task is already released. Do not fabricate a new lease
            // transition or remove unrelated ownership records on an idempotent retry.
            if previous_assignee.is_empty() {
                return Ok(serde_json::json!({
                    "status": "ok",
                    "message": format!("Task {} is already released", id)
                }));
            }
            if previous_assignee != actor {
                return Ok(serde_json::json!({
                    "status": "conflict",
                    "reason": "not_assignee",
                    "assigned_to": previous_assignee,
                    "message": format!("Task {} may only be released by its current assignee", id)
                }));
            }

            // Release the task and clear its exclusive lease only if the observed
            // assignee is still current. This prevents a stale release from
            // clearing a newer claim acquired by another agent.
            let changed = conn
                .execute(
                    "UPDATE tasks
             SET assigned_to = '', assigned_at = NULL, lease_expires_at = NULL,
                 lease_lifecycle = ?1, updated_at = ?2, revision = revision + 1
             WHERE id = ?3 AND assigned_to = ?4",
                    crate::core::db::params![
                        LeaseLifecycle::Released.as_str(),
                        ts,
                        id,
                        previous_assignee
                    ],
                )
                .map_err(error::DecapodError::StorageError)?;
            if changed != 1 {
                return Ok(serde_json::json!({
                    "status": "conflict",
                    "reason": "stale_release",
                    "message": format!("Task {} changed while release was in progress", id),
                }));
            }
            if !previous_assignee.is_empty() {
                conn.execute(
                    "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                    crate::core::db::params![id, previous_assignee],
                )?;
                sync_legacy_owner_column(conn, id)?;
            }
            authoring::retire_task_bindings_on_conn(conn, id, actor, "task.release", &ts)?;
            crate::core::effective_grant::transition_child_reservations_on_conn(
                conn,
                &ts,
                actor,
                id,
                crate::core::effective_grant::ReservationStatus::Released,
            )?;

            // Create release event
            let ev = TodoEvent {
                ts: ts.clone(),
                event_id: crate::core::ulid::new_ulid(),
                event_type: "task.release".to_string(),
                status: "success".to_string(),
                task_id: Some(id.to_string()),
                payload: serde_json::json!({
                    "previous_assignee": previous_assignee,
                }),
                actor: actor.to_string(),
            };
            append_event(conn, &ev)?;
            insert_event(conn, &ev).map_err(error::DecapodError::StorageError)?;

            Ok(serde_json::json!({
                "status": "ok",
                "message": format!("Task {} released", id)
            }))
        },
    )?;

    if result.get("status").and_then(|v| v.as_str()) == Some("ok") {
        let _ = DbBroker::cache_invalidate_key(&db_path, CLAIM_STATUS_CACHE_SCOPE, id);
    }

    Ok(serde_json::json!({
        "ts": ts,
        "cmd": "todo.release",
        "status": result.get("status").and_then(|v| v.as_str()).unwrap_or("error"),
        "root": root.to_string_lossy(),
        "id": id,
        "result": result,
    }))
}

pub fn get_task(root: &Path, id: &str) -> Result<Option<Task>, error::DecapodError> {
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        let out = run_cloud_todo_command_with_factory(
            &project_root,
            &TodoCommand::Get { id: id.to_string() },
            &cloud,
            &identity,
            &factory,
            None,
            None,
        )?;
        let item = out.get("item").cloned().unwrap_or(JsonValue::Null);
        if item.is_null() {
            return Ok(None);
        }
        let storage_task: StorageTask = serde_json::from_value(item).map_err(|error| {
            error::DecapodError::ValidationError(format!("invalid cloud task payload: {error}"))
        })?;
        return Ok(Some(task_from_cloud_storage_task(&storage_task)));
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::get_task_state(&sidecar, id);
    }
    get_task_local(root, id)
}

pub(crate) fn get_task_local(root: &Path, id: &str) -> Result<Option<Task>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.get", |conn| {
        ensure_schema(conn)?;
        let mut stmt = conn.prepare("SELECT id,hash,title,description,tags,owner,due,ref,status,created_at,updated_at,completed_at,closed_at,dir_path,scope,parent_task_id,priority,depends_on,blocks,category,component,assigned_to,assigned_at,one_shot,revision FROM tasks WHERE id = ?1")?;
        let mut rows = stmt.query(crate::core::db::params![id])?;
        if let Some(row) = rows.next()? {
            let task_id: String = row.get(0)?;
            let owners = fetch_task_owners(conn, &task_id)?;
            let comments = fetch_task_comments(conn, &task_id)?;
            let tags_fallback: String = row.get(4)?;
            let tags = load_task_tags(conn, &task_id, &tags_fallback)?;
            Ok(Some(Task {
                id: task_id,
                hash: row.get(1)?,
                title: row.get(2)?,
                description: row.get(3)?,
                tags,
                owner: primary_owner_from_owners(&owners).unwrap_or_else(|| row.get(5).unwrap_or_default()),
                due: row.get(6)?,
                r#ref: row.get(7)?,
                status: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
                completed_at: row.get(11)?,
                closed_at: row.get(12)?,
                dir_path: row.get(13)?,
                scope: row.get(14)?,
                parent_task_id: row.get(15)?,
                priority: row.get(16)?,
                depends_on: row.get(17)?,
                blocks: row.get(18)?,
                category: row.get(19)?,
                component: row.get(20)?,
                assigned_to: row.get(21).unwrap_or_default(),
                assigned_at: row.get(22)?,
                owners,
                comments,
                one_shot: row.get(23).unwrap_or(0),
                revision: row.get(24).unwrap_or(0),
            }))
        } else {
            Ok(None)
        }
    })
}

pub fn get_work_claim(
    root: &Path,
    id: &str,
) -> Result<Option<work_claim::WorkClaim>, error::DecapodError> {
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::get_work_claim_state_for_root(&sidecar, Some(root), id);
    }
    if !DbBroker::new(root).is_cloud() {
        return get_work_claim_local(root, id);
    }
    Ok(get_task(root, id)?.as_ref().map(task_only_work_claim))
}

/// A task-only backend has observed neither verification nor prerequisites.
pub(super) fn task_only_work_claim(task: &Task) -> work_claim::WorkClaim {
    let mut claim = work_claim::from_todo(task, &WorkClaimVerification::default(), None);
    claim.validation_status = work_claim::WorkClaimValidationStatus::Unknown;
    claim
}

struct TaskObservation {
    task: Task,
    expires: Option<String>,
    generation: Option<u32>,
    lifecycle: Option<LeaseLifecycle>,
}

// Read lifecycle, last holder, expiry and generation in the same SQLite row. No
// mutable task text, owner list, comments or tags are needed for this projection.
fn load_task_on_conn(
    conn: &Connection,
    id: &str,
) -> Result<Option<TaskObservation>, error::DecapodError> {
    if !conn.has_table("tasks")? {
        return Ok(None);
    }
    let columns = conn.columns("tasks")?;
    let field = |name: &'static str| {
        if columns.iter().any(|column| column == name) {
            name
        } else {
            "NULL"
        }
    };
    let sql = format!(
        "SELECT id,ref,status,created_at,updated_at,dir_path,scope,assigned_to,revision,{},{},{} FROM tasks WHERE id=?1",
        field("lease_expires_at"),
        field("lease_generation"),
        field("lease_lifecycle")
    );
    Ok(conn
        .query_row(&sql, [id], |row| {
            Ok(TaskObservation {
                task: Task {
                    id: row.get(0)?,
                    r#ref: row.get(1)?,
                    status: row.get(2)?,
                    created_at: row.get(3)?,
                    updated_at: row.get(4)?,
                    dir_path: row.get(5)?,
                    scope: row.get(6)?,
                    assigned_to: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    revision: row.get(8)?,
                    hash: String::new(),
                    title: String::new(),
                    description: String::new(),
                    tags: String::new(),
                    owner: String::new(),
                    due: None,
                    completed_at: None,
                    closed_at: None,
                    parent_task_id: None,
                    priority: String::new(),
                    depends_on: String::new(),
                    blocks: String::new(),
                    category: String::new(),
                    component: String::new(),
                    assigned_at: None,
                    owners: Vec::new(),
                    comments: Vec::new(),
                    one_shot: 0,
                },
                expires: row.get(9)?,
                generation: row
                    .get::<_, Option<i64>>(10)?
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|v| *v > 0),
                lifecycle: row
                    .get::<_, Option<String>>(11)?
                    .as_deref()
                    .map(|s| LeaseLifecycle::parse(Some(s))),
            })
        })
        .optional()?)
}

// A read-only SQLite connection can observe a different committed snapshot
// between statements. Reject a mixed tuple, including when the subject changes.
fn stable_claim_observation<T>(
    conn: &Connection,
    read: impl FnOnce() -> Result<T, error::DecapodError>,
) -> Result<T, error::DecapodError> {
    let version = || {
        conn.query_row("SELECT data_version FROM pragma_data_version", [], |r| {
            r.get::<_, i64>(0)
        })
    };
    let before = version()?;
    let result = read()?;
    if before != version()? {
        return Err(error::DecapodError::ValidationError(
            "WORK_CLAIM_OBSERVATION_CHANGED: retry the read".into(),
        ));
    }
    Ok(result)
}

pub(crate) fn get_work_claim_local(
    root: &Path,
    id: &str,
) -> Result<Option<work_claim::WorkClaim>, error::DecapodError> {
    let db_path = todo_db_path(root);
    if !db_path.exists() {
        return Ok(None);
    }
    let trajectory_id = std::env::current_dir()
        .ok()
        .and_then(|dir| crate::core::store::find_decapod_project_root(&dir).ok())
        .and_then(|project_root| {
            // Workspace cookies describe their own repository. Comparing a task ID
            // alone can attach the caller's trajectory to another store.
            let observed = root.canonicalize().ok()?;
            let owner = crate::core::store::find_governance_root(&project_root);
            if owner.join(".decapod/data").canonicalize().ok()? != observed {
                return None;
            }
            crate::core::trajectory::load_trajectory_cookie(&project_root).ok()
        })
        .flatten()
        .and_then(|trajectory| {
            (trajectory.task_id.as_deref() == Some(id)).then_some(trajectory.run_id)
        });
    let ts = now_iso();
    crate::core::db::with_local_readonly_bounded(
        &db_path,
        crate::core::db::DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT,
        "todo.work-claim",
        "Retry `decapod todo work-claim --id <id> --format json` after concurrent Local datastore transactions finish.",
        |conn| {
            stable_claim_observation(conn, || {
                let Some(TaskObservation {
                    task,
                    expires: lease_expires_at,
                    generation,
                    lifecycle,
                }) = load_task_on_conn(conn, id)?
                else {
                    return Ok(None);
                };
                let verification = if conn.has_table("task_verification")? {
                    let row: Option<(Option<String>, Option<String>)> = conn
                        .query_row(
                            "SELECT last_verified_status, verification_artifacts
                         FROM task_verification WHERE todo_id = ?1",
                            crate::core::db::params![id],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()
                        .map_err(error::DecapodError::StorageError)?;
                    match row {
                        Some((last_verified_status, artifacts)) => WorkClaimVerification {
                            last_verified_status,
                            verification_artifacts: artifacts
                                .as_deref()
                                .filter(|raw| !raw.trim().is_empty())
                                .and_then(|raw| serde_json::from_str(raw).ok()),
                        },
                        None => WorkClaimVerification::default(),
                    }
                } else {
                    WorkClaimVerification::default()
                };
                let mut claim = work_claim::from_todo_with_lease(
                    &task,
                    &verification,
                    trajectory_id.clone(),
                    lease_expires_at,
                    Some(&ts),
                );
                let dependency_readiness = load_dependency_readiness(conn, id)?;
                claim.lease_generation = generation;
                claim.lease_lifecycle = lifecycle;
                if let Some(
                    state @ (LeaseLifecycle::Yielded
                    | LeaseLifecycle::Expired
                    | LeaseLifecycle::Released),
                ) = lifecycle
                {
                    claim.lease_state = Some(state.as_str().into());
                }
                work_claim::apply_dependency_readiness(&mut claim, dependency_readiness);
                Ok(Some(claim))
            })
        },
    )
}

pub fn list_tasks(
    root: &Path,
    status: Option<String>,
    scope: Option<String>,
    tags: Option<String>,
    title_search: Option<String>,
    dir: Option<String>,
) -> Result<Vec<Task>, error::DecapodError> {
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        let out = run_cloud_todo_command_with_factory(
            &project_root,
            &TodoCommand::List {
                status: status.unwrap_or_else(|| "all".to_string()),
                scope,
                tags,
                title_search,
                dir,
            },
            &cloud,
            &identity,
            &factory,
            None,
            None,
        )?;
        let items = out
            .get("items")
            .cloned()
            .unwrap_or_else(|| JsonValue::Array(Vec::new()));
        let storage_tasks: Vec<StorageTask> = serde_json::from_value(items).map_err(|error| {
            error::DecapodError::ValidationError(format!(
                "invalid cloud task list payload: {error}"
            ))
        })?;
        return Ok(storage_tasks
            .iter()
            .map(task_from_cloud_storage_task)
            .collect());
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::list_tasks_state(&sidecar, status, scope, tags, title_search, dir);
    }
    list_tasks_local(root, status, scope, tags, title_search, dir)
}

pub(crate) fn list_tasks_local(
    root: &Path,
    status: Option<String>,
    scope: Option<String>,
    tags: Option<String>,
    title_search: Option<String>,
    dir: Option<String>,
) -> Result<Vec<Task>, error::DecapodError> {
    let broker = DbBroker::new(root);
    let db_path = todo_db_path(root);

    broker.with_conn(&db_path, "decapod", None, "todo.list", |conn| {
        ensure_schema(conn)?;

        let mut query = "SELECT id,hash,title,description,tags,owner,due,ref,status,created_at,updated_at,completed_at,closed_at,dir_path,scope,parent_task_id,priority,depends_on,blocks,category,component,assigned_to,assigned_at,one_shot,revision FROM tasks WHERE 1=1".to_string();
        let mut params: Vec<Box<dyn ToSql>> = Vec::new();

        if let Some(s) = status {
            query.push_str(" AND status = ?");
            params.push(Box::new(s));
        }
        if let Some(s) = scope {
            query.push_str(" AND scope = ?");
            params.push(Box::new(s));
        }
        if let Some(t) = tags {
            query.push_str(" AND tags LIKE ?");
            params.push(Box::new(format!("%{t}%")));
        }
        if let Some(ts) = title_search {
            query.push_str(" AND title LIKE ?");
            params.push(Box::new(format!("%{ts}%")));
        }
        if let Some(d) = dir {
            let abs = Path::new(&d)
                .canonicalize()
                .map_err(error::DecapodError::IoError)?
                .to_string_lossy()
                .to_string();
            query.push_str(" AND dir_path = ?");
            params.push(Box::new(abs));
        }

        query.push_str(" ORDER BY updated_at DESC");

        let mut stmt = conn.prepare(&query)?;
        let params_as_dyn: Vec<&dyn ToSql> = params.iter().map(|p| p.as_ref()).collect();
        let mut rows = stmt
            .query(crate::core::db::params_from_iter(params_as_dyn.iter().copied()))
            .map_err(error::DecapodError::StorageError)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(error::DecapodError::StorageError)? {
            let task_id: String = row.get(0).map_err(error::DecapodError::StorageError)?;
            let owners = fetch_task_owners(conn, &task_id)?;
            let comments = fetch_task_comments(conn, &task_id)?;
            let tags_fallback: String = row.get(4).map_err(error::DecapodError::StorageError)?;
            let tags = load_task_tags(conn, &task_id, &tags_fallback)?;
            out.push(Task {
                id: task_id,
                hash: row.get(1).map_err(error::DecapodError::StorageError)?,
                title: row.get(2).map_err(error::DecapodError::StorageError)?,
                description: row.get(3).map_err(error::DecapodError::StorageError)?,
                tags,
                owner: primary_owner_from_owners(&owners).unwrap_or_else(|| row.get(5).unwrap_or_default()),
                due: row.get(6).map_err(error::DecapodError::StorageError)?,
                r#ref: row.get(7).map_err(error::DecapodError::StorageError)?,
                status: row.get(8).map_err(error::DecapodError::StorageError)?,
                created_at: row.get(9).map_err(error::DecapodError::StorageError)?,
                updated_at: row.get(10).map_err(error::DecapodError::StorageError)?,
                completed_at: row.get(11).map_err(error::DecapodError::StorageError)?,
                closed_at: row.get(12).map_err(error::DecapodError::StorageError)?,
                dir_path: row.get(13).map_err(error::DecapodError::StorageError)?,
                scope: row.get(14).map_err(error::DecapodError::StorageError)?,
                parent_task_id: row.get(15).map_err(error::DecapodError::StorageError)?,
                priority: row.get(16).map_err(error::DecapodError::StorageError)?,
                depends_on: row.get(17).map_err(error::DecapodError::StorageError)?,
                blocks: row.get(18).map_err(error::DecapodError::StorageError)?,
                category: row.get(19).map_err(error::DecapodError::StorageError)?,
                component: row.get(20).map_err(error::DecapodError::StorageError)?,
                assigned_to: row
                    .get(21)
                    .map_err(error::DecapodError::StorageError)
                    .unwrap_or_default(),
                assigned_at: row.get(22).map_err(error::DecapodError::StorageError)?,
                owners,
                comments,
                one_shot: row.get(23).map_err(error::DecapodError::StorageError).unwrap_or(0),
                revision: row.get(24).map_err(error::DecapodError::StorageError).unwrap_or(0),
            });
        }
        Ok(out)
    })
}

pub fn rebuild_from_events(root: &Path) -> Result<serde_json::Value, error::DecapodError> {
    let conn = connect_todo(root)?;
    ensure_schema(&conn)?;
    // One-shot: import any residual live legacy JSONL, then SQLite is sole authority.
    let imported = crate::core::events::import_legacy_jsonl(root, &conn)?;
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM events WHERE stream = 'todo'",
        [],
        |row| row.get(0),
    )?;
    if count > 0 || imported > 0 {
        return Ok(serde_json::json!({
            "ts": now_iso(),
            "cmd": "todo.rebuild",
            "status": "ok",
            "root": root.to_string_lossy(),
            "events": count,
            "imported_legacy_jsonl": imported,
            "source": if imported > 0 { "legacy_jsonl_import_then_events" } else { "events" },
            "task_projection_replayed": false,
            "recovery": "todo journal verify; explicit guarded todo journal restore",
            "note": "legacy event import/count only; task recovery requires complete versioned checkpoints"
        }));
    }

    Ok(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.rebuild",
        "status": "ok",
        "root": root.to_string_lossy(),
        "events": 0,
        "source": "empty",
        "task_projection_replayed": false,
        "note": "no canonical events; no historical task reconstruction performed"
    }))
}

pub fn rebuild_db_from_events(events: &Path, out_db: &Path) -> Result<u64, error::DecapodError> {
    let broker = DbBroker::new(out_db.parent().unwrap());

    broker.with_conn(out_db, "decapod", None, "todo.rebuild_internal", |conn| {
        refuse_task_journal_migration(conn, "legacy JSONL task reducer")?;
        ensure_schema(conn)?;

        let f = OpenOptions::new()
            .read(true)
            .open(events)
            .map_err(error::DecapodError::IoError)?;
        let reader = BufReader::new(f);

        let mut count = 0u64;
        for line in reader.lines() {
            let line = line.map_err(error::DecapodError::IoError)?;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let ev: TodoEvent = serde_json::from_str(line).map_err(|e| {
                error::DecapodError::ValidationError(format!("Invalid JSONL event: {e}"))
            })?;
            count += 1;

            // Skip incomplete pending events (crash recovery)
            if ev.status == "pending" {
                continue;
            }

            // Sole writer is the unified events stream (#1127).
            append_event(conn, &ev)?;

            match ev.event_type.as_str() {
                "task.add" => {
                    let id = ev.task_id.clone().ok_or_else(|| {
                        error::DecapodError::ValidationError("task.add missing task_id".into())
                    })?;
                    let hash = ev
                        .payload
                        .get("hash")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| task_hash_from_id(&id));
                    let title = ev
                        .payload
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let tags = ev
                        .payload
                        .get("tags")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let description = ev
                        .payload
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let owner = ev
                        .payload
                        .get("owner")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let due = ev
                        .payload
                        .get("due")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let r#ref = ev
                        .payload
                        .get("ref")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let dir_path = ev
                        .payload
                        .get("dir_path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let scope = ev
                        .payload
                        .get("scope")
                        .and_then(|v| v.as_str())
                        .unwrap_or("root")
                        .to_string();
                    let parent_task_id = ev
                        .payload
                        .get("parent_task_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());
                    let priority = ev
                        .payload
                        .get("priority")
                        .and_then(|v| v.as_str())
                        .unwrap_or("medium")
                        .to_string();
                    let depends_on = ev
                        .payload
                        .get("depends_on")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let blocks = ev
                        .payload
                        .get("blocks")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let category = ev
                        .payload
                        .get("category")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let component = ev
                        .payload
                        .get("component")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let assigned_to = ev
                        .payload
                        .get("assigned_to")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let assigned_at = if assigned_to.is_empty() {
                        None
                    } else {
                        Some(ev.ts.clone())
                    };

                    conn.execute(
                        "INSERT OR REPLACE INTO tasks(id,hash,title,description,tags,owner,due,ref,status,created_at,updated_at,completed_at,closed_at,dir_path,scope,parent_task_id,priority,depends_on,blocks,category,component,assigned_to,assigned_at)
                         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'open',?9,?10,NULL,NULL,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
                        crate::core::db::params![id, hash, title, description, tags, owner, due, r#ref, ev.ts, ev.ts, dir_path, scope, parent_task_id, priority, depends_on, blocks, category, component, assigned_to, assigned_at],
                    )?;
                    sync_task_tags(conn, &id, &tags)?;

                    if let Some(owners) = ev.payload.get("owners").and_then(|v| v.as_array()) {
                        for (idx, owner_value) in owners.iter().enumerate() {
                            if let Some(owner_agent) = owner_value.as_str() {
                                if owner_agent.is_empty() {
                                    continue;
                                }
                                let claim_type = if idx == 0 { "primary" } else { "secondary" };
                                let _ =
                                    upsert_task_owner(conn, &id, owner_agent, claim_type, &ev.ts)?;
                            }
                        }
                    } else if !owner.is_empty() {
                        let _ = upsert_task_owner(conn, &id, &owner, "primary", &ev.ts)?;
                    }
                    sync_legacy_owner_column(conn, &id)?;
                    sync_task_dependencies(conn, &id, &depends_on, &ev.ts)?;
                }
                "task.done" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    conn.execute(
                        "UPDATE tasks SET status='done', updated_at=?1, completed_at=?1 WHERE id=?2",
                        crate::core::db::params![ev.ts, id],
                    )?;
                }
                "task.archive" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    conn.execute(
                        "UPDATE tasks SET status='archived', updated_at=?1, closed_at=?1 WHERE id=?2",
                        crate::core::db::params![ev.ts, id],
                    )?;
                }
                "task.comment" => {}
                "task.worker.run" => {}
                "task.edit" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    if let Some(title) = ev.payload.get("title").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET title = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![title, ev.ts, id],
                        )?;
                    }
                    if let Some(description) = ev.payload.get("description").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET description = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![description, ev.ts, id],
                        )?;
                    }
                    if let Some(owner) = ev.payload.get("owner").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET owner = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![owner, ev.ts, id],
                        )?;
                    }
                    if let Some(tags) = ev.payload.get("tags").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET tags = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![tags, ev.ts, id],
                        )?;
                        sync_task_tags(conn, &id, tags)?;
                    }
                    if let Some(due) = ev.payload.get("due").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET due = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![due, ev.ts, id],
                        )?;
                    }
                    if let Some(r#ref) = ev.payload.get("ref").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET ref = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![r#ref, ev.ts, id],
                        )?;
                    }
                    if let Some(priority) = ev.payload.get("priority").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET priority = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![priority, ev.ts, id],
                        )?;
                    }
                    if let Some(depends_on) = ev.payload.get("depends_on").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET depends_on = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![depends_on, ev.ts, id],
                        )?;
                        sync_task_dependencies(conn, &id, depends_on, &ev.ts)?;
                    }
                    if let Some(blocks) = ev.payload.get("blocks").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET blocks = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![blocks, ev.ts, id],
                        )?;
                    }
                    if let Some(category) = ev.payload.get("category").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET category = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![category, ev.ts, id],
                        )?;
                    }
                    if let Some(component) = ev.payload.get("component").and_then(|v| v.as_str()) {
                        conn.execute(
                            "UPDATE tasks SET component = ?1, updated_at = ?2 WHERE id = ?3",
                            crate::core::db::params![component, ev.ts, id],
                        )?;
                    }
                }
                "task.claim" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    let assigned_to = ev
                        .payload
                        .get("assigned_to")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    conn.execute(
                        "UPDATE tasks SET assigned_to = ?1, assigned_at = ?2, updated_at = ?2 WHERE id = ?3",
                        crate::core::db::params![assigned_to, ev.ts, id],
                    )?;
                }
                "task.release" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    conn.execute(
                        "UPDATE tasks SET assigned_to = '', assigned_at = NULL, updated_at = ?1 WHERE id = ?2",
                        crate::core::db::params![ev.ts, id],
                    )?;
                }
                "task.handoff" => {
                    let id = ev.task_id.clone().unwrap_or_default();
                    let to = ev.payload.get("to").and_then(|v| v.as_str()).unwrap_or("");
                    conn.execute(
                        "UPDATE tasks SET assigned_to = ?1, assigned_at = ?2, updated_at = ?2 WHERE id = ?3",
                        crate::core::db::params![to, ev.ts, id],
                    )?;
                }

                "agent.heartbeat" => {
                    let agent_id = ev
                        .payload
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&ev.actor);

                    touch_agent_presence(conn, agent_id, &ev.ts)?;
                }
                "agent.session.cleanup" | "policy.basic_shared_claim.used" => {
                    // Audit-only records do not independently mutate the projection.
                }
                "ownership.claim" => {
                    let task_id = ev.task_id.clone().unwrap_or_default();
                    let agent_id = ev.payload.get("agent_id").and_then(|v| v.as_str()).unwrap_or(&ev.actor);
                    let claim_type = ev.payload.get("claim_type").and_then(|v| v.as_str()).unwrap_or("secondary");
                    let claim_id = ev.payload.get("claim_id").and_then(|v| v.as_str()).unwrap_or("");
                    let existing_id: Option<String> = conn
                        .query_row(
                            "SELECT id FROM task_owners WHERE task_id = ?1 AND agent_id = ?2 ORDER BY claimed_at LIMIT 1",
                            crate::core::db::params![task_id, agent_id],
                            |row| row.get(0),
                        )
                        .optional()
                        .map_err(error::DecapodError::StorageError)?;
                    if let Some(existing_id) = existing_id {
                        conn.execute(
                            "UPDATE task_owners SET claim_type = ?1, claimed_at = ?2 WHERE id = ?3",
                            crate::core::db::params![claim_type, ev.ts, existing_id],
                        )?;
                    } else {
                        let insert_id = if claim_id.is_empty() {
                            crate::core::ulid::new_ulid()
                        } else {
                            claim_id.to_string()
                        };
                        conn.execute(
                            "INSERT INTO task_owners(id, task_id, agent_id, claimed_at, claim_type)
                             VALUES(?1, ?2, ?3, ?4, ?5)",
                            crate::core::db::params![insert_id, task_id, agent_id, ev.ts, claim_type],
                        )?;
                    }
                    sync_legacy_owner_column(conn, &task_id)?;
                }
                "ownership.release" => {
                    let task_id = ev.task_id.clone().unwrap_or_default();
                    let agent_id = ev.payload.get("agent_id").and_then(|v| v.as_str()).unwrap_or(&ev.actor);
                    conn.execute(
                        "DELETE FROM task_owners WHERE task_id = ?1 AND agent_id = ?2",
                        crate::core::db::params![task_id, agent_id],
                    )?;
                    sync_legacy_owner_column(conn, &task_id)?;
                }
                "agent.expertise" => {
                    let agent_id = ev.payload.get("agent_id").and_then(|v| v.as_str()).unwrap_or(&ev.actor);
                    let category = ev.payload.get("category").and_then(|v| v.as_str()).unwrap_or("");
                    let expertise_level = ev.payload.get("expertise_level").and_then(|v| v.as_str()).unwrap_or("intermediate");
                    ensure_agent_row(conn, agent_id, &ev.ts)?;
                    let mut entries = load_agent_expertise_entries(conn, agent_id)?;
                    if let Some(existing) = entries.iter_mut().find(|e| e.category == category) {
                        existing.level = expertise_level.to_string();
                        existing.updated_at = ev.ts.clone();
                    } else {
                        entries.push(AgentExpertiseEntry {
                            id: crate::core::ulid::new_ulid(),
                            category: category.to_string(),
                            level: expertise_level.to_string(),
                            claimed_at: ev.ts.clone(),
                            updated_at: ev.ts.clone(),
                        });
                    }
                    save_agent_expertise_entries(conn, agent_id, &entries, &ev.ts)?;
                }
                "task.verify.capture" | "task.verify.result" | "task.verify.recover" => {
                    let id = ev.task_id.clone().ok_or_else(|| {
                        error::DecapodError::ValidationError(format!(
                            "{} missing task_id",
                            ev.event_type
                        ))
                    })?;
                    let proof_plan = ev
                        .payload
                        .get("proof_plan")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!([]));
                    let mut artifacts = ev
                        .payload
                        .get("verification_artifacts")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    // Legacy replay does not reconstruct complete revision/custody history.
                    // Keep the evidence, but require real recapture before accepting it.
                    if let Some(object) = artifacts.as_object_mut() {
                        object.remove("task_revision");
                    }
                    let last_verified_status = ev
                        .payload
                        .get("last_verified_status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown");
                    let last_verified_notes = ev
                        .payload
                        .get("last_verified_notes")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let verification_policy_days = ev
                        .payload
                        .get("verification_policy_days")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(90);

                    conn.execute(
                        "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
                         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?4)
                         ON CONFLICT(todo_id) DO UPDATE SET
                           proof_plan=excluded.proof_plan,
                           verification_artifacts=excluded.verification_artifacts,
                           last_verified_at=excluded.last_verified_at,
                           last_verified_status=excluded.last_verified_status,
                           last_verified_notes=excluded.last_verified_notes,
                           verification_policy_days=excluded.verification_policy_days,
                           updated_at=excluded.updated_at",
                        crate::core::db::params![
                            id,
                            serde_json::to_string(&proof_plan).unwrap(),
                            if artifacts.is_null() {
                                None::<String>
                            } else {
                                Some(serde_json::to_string(&artifacts).unwrap())
                            },
                            ev.ts,
                            last_verified_status,
                            last_verified_notes,
                            verification_policy_days,
                        ],
                    )?;
                }
                "task.verify.prune" => {
                    let id = ev.task_id.clone().ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "task.verify.prune missing task_id".to_string(),
                        )
                    })?;
                    conn.execute("DELETE FROM task_verification WHERE todo_id = ?1", [&id])?;
                    conn.execute(
                        "UPDATE tasks SET status = 'open', completed_at = NULL, updated_at = ?1 WHERE id = ?2",
                        crate::core::db::params![ev.ts, id],
                    )?;
                }
                "task.proof.claimed" => {
                    let id = ev.task_id.clone().ok_or_else(|| {
                        error::DecapodError::ValidationError(
                            "task.proof.claimed missing task_id".to_string(),
                        )
                    })?;
                    let proof_plan = ev
                        .payload
                        .get("proof_plan")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!(["validate_passes"]));
                    let last_verified_notes = ev
                        .payload
                        .get("last_verified_notes")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Proof hooks pending verification");

                    conn.execute(
                        "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
                         VALUES(?1, ?2, NULL, ?3, 'CLAIMED', ?4, 90, ?3)
                         ON CONFLICT(todo_id) DO UPDATE SET
                           proof_plan=excluded.proof_plan,
                           last_verified_at=excluded.last_verified_at,
                           last_verified_status=excluded.last_verified_status,
                           last_verified_notes=excluded.last_verified_notes,
                           verification_policy_days=excluded.verification_policy_days,
                           updated_at=excluded.updated_at",
                        crate::core::db::params![
                            id,
                            serde_json::to_string(&proof_plan).unwrap(),
                            ev.ts,
                            last_verified_notes,
                        ],
                    )?;
                }
                "task.delegation.policy" | "task.delegation.reserve" => {}
                _ => {
                    return Err(error::DecapodError::ValidationError(format!(
                        "Unknown event_type '{}'",
                        ev.event_type
                    )));
                }
            }
        }
        Ok(count)
    })
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "todo",
        "version": "0.2.0",
        "description": "Manage TODO tasks",
        "commands": [
            { "name": "add", "parameters": ["title", "tags", "owner", "due", "ref", "dir", "priority", "depends_on", "blocks", "parent"] },
            { "name": "list", "parameters": ["status", "scope", "tags", "title_search", "dir"] },
            { "name": "get", "parameters": ["id"] },
            { "name": "show", "parameters": ["id"] },
            { "name": "done", "parameters": ["id", "validated", "artifact", "commit", "expected_revision"] },
            { "name": "archive", "parameters": ["id", "expected_revision"] },
            { "name": "comment", "parameters": ["id", "comment", "expected_revision"] },
            { "name": "edit", "parameters": ["id", "title", "description", "owner", "category", "expected_revision"] },
            { "name": "claim", "parameters": ["id", "agent", "mode", "lease_seconds", "intent_anchor"] },
            { "name": "claim-status", "parameters": ["id"] },
            { "name": "work-claim", "parameters": ["id"] },
            { "name": "renew", "parameters": ["id", "agent", "lease_seconds"] },
            { "name": "yield", "parameters": ["id", "agent", "reason"] },
            { "name": "fleet", "parameters": ["agent"] },
            { "name": "delegate", "parameters": ["parent", "child", "recipient", "allow", "deny", "op", "resource", "budget-total", "budget-child", "depth"] },
            { "name": "release", "parameters": ["id"] },
            { "name": "categories", "parameters": [] },
            { "name": "register-agent", "parameters": ["agent", "category"] },
            { "name": "ownerships", "parameters": ["category", "agent"] },
            { "name": "heartbeat", "parameters": ["agent", "autoclaim", "max_claims"] },
            { "name": "presence", "parameters": ["agent"] },
            { "name": "worker-run", "parameters": ["agent", "task_id", "max_tasks", "lesson", "autoclose"] },
            { "name": "handoff", "parameters": ["id", "to", "from", "summary", "lease_seconds"] },
            { "name": "add-owner", "parameters": ["id", "agent", "claim_type"] },
            { "name": "remove-owner", "parameters": ["id", "agent"] },
            { "name": "list-owners", "parameters": ["id"] },
            { "name": "register-expertise", "parameters": ["agent", "category", "level"] },
            { "name": "expertise", "parameters": ["agent", "category"] },

            { "name": "journal", "subcommands": [{"name":"checkpoint","parameters":[]},{"name":"verify","parameters":[]},{"name":"restore","parameters":["expected_current_digest"]}] },
            { "name": "transfer", "subcommands": [{"name":"export","parameters":["id","to","output"]},{"name":"recover","parameters":["id","transfer_id","output"]},{"name":"import","parameters":["input","expected_digest","accept_source_transfer"]}] },
            { "name": "rebuild", "parameters": [] }
        ],
        "task_columns": [
            "id", "hash", "title", "description", "tags", "owner", "status", "created_at", "updated_at",
            "priority", "depends_on", "blocks", "category", "assigned_to", "parent_task_id", "one_shot",
            "lease_expires_at", "lease_generation", "lease_lifecycle", "intent_anchor", "revision"
        ],
        "id_format": "<type4>_<16-alnum>",
        "hash_format": "first 6 chars after '<type4>_'",
        "task_id_types": TODO_TASK_TYPES,
        "dependency_tables": [
            "task_dependencies(task_id, depends_on_task_id, created_at)"
        ],
        "storage": ["decapod.db:tasks", "decapod.db:todo_events"],
        "work_claim_projection": {
            "source_of_truth": ["decapod.db:tasks", "decapod.db:todo_events"],
            "claim_id": "todo:<todo_id>",
            "intent_id": "intent:todo:<todo_id>",
            "attempt": "1 until a trajectory binds a retry",
            "ownership": {
                "agent": "todo task owner",
                "branch": "workspace subsystem",
                "worktree": "workspace subsystem",
                "conflict": "exclusive todo claim; shared claims remain explicit"
            },
            "proof": {
                "refs": "verification proof-plan output hashes and file-artifact hashes",
                "passed_done": "complete",
                "failed_done": "blocked"
            },
            "dependencies": {
                "source_of_truth": ["decapod.db:tasks.depends_on", "decapod.db:task_dependencies", "decapod.db:task_verification"],
                "states": ["ready", "waiting", "missing", "proof_blocked", "cycle"],
                "claim_gate": "all dependencies must be complete with passing proof",
                "completion_gate": "dependency readiness is re-evaluated before done",
                "projection": "the same typed readiness drives work-claim and fleet output"
            },
            "cloud_boundary": "sync the projection only after local todo and trajectory authority are established"
        }
    })
}

fn resolve_task_id_arg(
    id_flag: &Option<String>,
    id_positional: &Option<String>,
    command: &str,
) -> Result<String, error::DecapodError> {
    match (id_flag.as_deref(), id_positional.as_deref()) {
        (Some(a), Some(b)) if a != b => Err(error::DecapodError::ValidationError(format!(
            "{command} received conflicting IDs (--id={a} vs positional={b})"
        ))),
        (Some(id), _) => Ok(id.to_string()),
        (None, Some(id)) => Ok(id.to_string()),
        (None, None) => Err(error::DecapodError::ValidationError(format!(
            "{command} requires a task ID (use --id <ID> or positional <ID>)"
        ))),
    }
}

fn summarize_claim_container_error(err: &str) -> String {
    if err.contains("container_runtime_preflight_failed") {
        return "Container runtime preflight failed. Check Docker/Podman availability and permissions."
            .to_string();
    }

    err.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("container runtime unavailable")
        .chars()
        .take(240)
        .collect()
}

fn claim_container_warning(detail: &str) -> JsonValue {
    serde_json::json!({
        "status": "warning", "code": "container_autorun_unavailable",
        "message": "Task claimed; optional container preparation did not complete.",
        "detail": summarize_claim_container_error(detail),
        "next": "Inspect workspace status and prune abandoned owned containers before explicitly retrying decapod auto container run. The task claim remains committed."
    })
}

fn run_claim_container_followup(
    store: &Store,
    agent: &str,
    id: &str,
    title: &str,
    request_id: Option<&str>,
) -> JsonValue {
    eprintln!(
        "Task claim committed: {id}; container preparation pending. Recovery: decapod workspace status; inspect before workspace prune."
    );
    if let Some(request_id) = request_id {
        eprintln!("Claim recovery request ID: {request_id:?}");
    }
    match container::run_container_for_claim(store, agent, id, title) {
        Ok(result) => serde_json::json!({"status": "ok", "result": result}),
        Err(err) => claim_container_warning(&err.to_string()),
    }
}

// The once-only receipt is committed before invoking external processes. A crash
// after that handoff remains explicitly uncertain and never reruns user commands.
fn claim_followup_once(
    root: &Path,
    request_id: &str,
    launch: impl FnOnce() -> JsonValue,
) -> Result<JsonValue, error::DecapodError> {
    use crate::core::events;
    let key = format!("claim.container.{request_id}");
    let broker = DbBroker::new(root);
    let existing = broker.with_transaction(
        &todo_db_path(root),
        "decapod",
        None,
        "todo.claim.container.reserve",
        |conn| {
            type LifecycleEventRow = (
                String,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
                String,
            );
            let existing: Option<LifecycleEventRow> = conn
                .query_row(
                    "SELECT event_id, ts, event_type, actor, subject_kind, subject_id, payload
             FROM events
             WHERE stream = ?1 AND event_type = ?2
             ORDER BY seq DESC LIMIT 1",
                    params![events::WORKSPACE_LIFECYCLE, key],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                        ))
                    },
                )
                .optional()?;
            if existing.is_none() {
                events::append_on_conn(
                    conn,
                    events::WORKSPACE_LIFECYCLE,
                    &serde_json::json!({
                        "event_id": crate::core::ulid::new_ulid(), "event_type": key,
                        "ts": now_iso(), "phase": "started", "request_id": request_id,
                    }),
                )?;
            }
            Ok(existing)
        },
    )?;
    if let Some((event_id, ts, event_type, actor, subject_kind, subject_id, raw)) = existing {
        let receipt: JsonValue = events::reconstruct_stored_payload(
            events::WORKSPACE_LIFECYCLE,
            &event_id,
            &ts,
            &event_type,
            &actor,
            subject_kind.as_deref(),
            subject_id.as_deref(),
            &raw,
        )?;
        return Ok(receipt.get("result").cloned().unwrap_or_else(|| claim_container_warning(
            "Container follow-up already started or was interrupted; automatic retry is suppressed to avoid duplicating the command.")));
    }
    let result = launch(); // no broker election lease or database lock is held
    events::append(
        root,
        events::WORKSPACE_LIFECYCLE,
        &serde_json::json!({
            "event_id": crate::core::ulid::new_ulid(), "event_type": key,
            "ts": now_iso(), "phase": "finished", "request_id": request_id, "result": result,
        }),
    )?;
    Ok(result)
}

fn claim_preparation_is_current(
    root: &Path,
    id: &str,
    agent: &str,
    acknowledged: &JsonValue,
) -> Result<bool, error::DecapodError> {
    let Some(generation) = acknowledged["result"]["lease_generation"].as_u64() else {
        return Ok(false);
    };
    if acknowledged["result"]["assigned_to"] != agent {
        return Ok(false);
    }
    DbBroker::new(root).with_conn(&todo_db_path(root), "decapod", None, "todo.claim.container.verify", |conn| {
        let current: Option<(String, String, u64, Option<String>)> = conn.query_row(
            "SELECT status, assigned_to, COALESCE(lease_generation, 0), lease_expires_at FROM tasks WHERE id = ?1",
            [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))).optional()?;
        Ok(current.is_some_and(|(status, owner, actual_generation, expires)| {
            !matches!(status.as_str(), "done" | "archived") && owner == agent && actual_generation == generation
                && expires.as_deref().and_then(parse_epoch_z).is_some_and(|expiry| expiry > now_unix_secs())
        }))
    })
}

/// Runs only on the requesting client, after the broker has acknowledged and
/// relinquished its own leadership, if elected. Inputs come from the parsed CLI, never response commands.
pub fn finish_broker_claim_response(
    store: &Store,
    cli: &TodoCli,
    stdout: &str,
    request_id: &str,
) -> String {
    let root = &store.root;
    let TodoCommand::Claim {
        id,
        agent,
        mode: ClaimMode::Exclusive,
        ..
    } = &cli.command
    else {
        return stdout.to_owned();
    };
    let Ok(mut out) = serde_json::from_str::<JsonValue>(stdout) else {
        return stdout.to_owned();
    };
    if out["cmd"] != "todo.claim"
        || out["id"] != *id
        || out["status"] != "ok"
        || out["container"]["code"] != "claim_container_followup"
    {
        return stdout.to_owned();
    }
    let default_agent = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".into());
    let agent = agent.as_deref().unwrap_or(&default_agent);
    let result = claim_followup_once(root, request_id, || {
        match claim_preparation_is_current(root, id, agent, &out) {
            Ok(true) => {}
            Ok(false) => {
                return claim_container_warning(
                    "The acknowledged claim is no longer current; preparation was not launched.",
                );
            }
            Err(error) => return claim_container_warning(&error.to_string()),
        }
        match get_task(root, id) {
            Ok(Some(task)) => {
                run_claim_container_followup(store, agent, id, &task.title, Some(request_id))
            }
            Ok(None) => claim_container_warning(
                "Claimed task is no longer available; inspect claim status.",
            ),
            Err(err) => claim_container_warning(&err.to_string()),
        }
    })
    .unwrap_or_else(|err| claim_container_warning(&err.to_string()));
    out["container"] = result;
    format!(
        "{}\n",
        serde_json::to_string_pretty(&out).expect("claim response serializes")
    )
}

fn project_root_from_store_root(root: &Path) -> Result<std::path::PathBuf, error::DecapodError> {
    if root.file_name().and_then(|n| n.to_str()) == Some("data")
        && root
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some(".decapod")
        && let Some(project_root) = root.parent().and_then(Path::parent)
    {
        return Ok(project_root.to_path_buf());
    }
    if root.join(".decapod").exists() {
        return Ok(root.to_path_buf());
    }
    root.parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            error::DecapodError::Config(
                "unable to resolve the project root for cloud todo configuration".to_string(),
            )
        })
}

fn cloud_runtime_for_project(
    project_root: &Path,
) -> Result<Option<(CloudRuntimeConfig, RepositoryIdentity)>, error::DecapodError> {
    if !project_root.join(".decapod/config.toml").exists() {
        return Ok(None);
    }
    let selection = BackendSelection::from_project(project_root)?;
    if !selection.backend().is_cloud() {
        return Ok(None);
    }
    let cloud = CloudRuntimeConfig::logical_cloud()?;
    let identity = selection.repository_identity().cloned().ok_or_else(|| {
        error::DecapodError::ValidationError(
            "cloud todo runtime did not resolve a repository identity".to_string(),
        )
    })?;
    Ok(Some((cloud, identity)))
}

fn cloud_runtime(
    root: &Path,
) -> Result<Option<(CloudRuntimeConfig, RepositoryIdentity)>, error::DecapodError> {
    // `[repo] backend = "darkmatter"` / `"cloud"` routes natively through `todo_state::state_runtime`
    // (`SidecarStateRepo::open_cloud_memoria` via `memoria-core`) with zero Git-remote or SQLite gates.
    if crate::core::state_runtime::is_memoria_backed_store_root(root) {
        return Ok(None);
    }
    let project_root = project_root_from_store_root(root)?;
    cloud_runtime_for_project(&project_root)
}

fn inline_cloud_todo_factory(project_root: &Path) -> DactylCloudTodoStoreFactory {
    DactylCloudTodoStoreFactory {
        project_root: project_root.to_path_buf(),
        authenticated_context: std::cell::RefCell::new(None),
    }
}

pub(super) fn task_from_cloud_storage_task(task: &StorageTask) -> Task {
    let created_at =
        crate::core::time::format_rfc3339_nanos(task.created_at).unwrap_or_else(|_| now_iso());
    let updated_at = crate::core::time::format_rfc3339_nanos(task.updated_at)
        .unwrap_or_else(|_| created_at.clone());
    let completed_at =
        (task.status == "completed" || task.status == "done").then(|| updated_at.clone());
    Task {
        id: task.id.clone(),
        hash: task.hash.clone(),
        title: task.title.clone(),
        description: task.description.clone().unwrap_or_default(),
        tags: task.tags.join(","),
        owner: task.assignee.clone().unwrap_or_default(),
        due: None,
        r#ref: task.r#ref.clone(),
        status: task.status.clone(),
        created_at,
        updated_at,
        completed_at,
        closed_at: None,
        dir_path: task.dir_path.clone(),
        scope: task.scope.clone(),
        parent_task_id: None,
        priority: task.priority.clone(),
        depends_on: task.depends_on.join(","),
        blocks: task.blocks.join(","),
        category: task.category.clone(),
        component: task.component.clone(),
        assigned_to: task.assignee.clone().unwrap_or_default(),
        assigned_at: None,
        owners: Vec::new(),
        comments: Vec::new(),
        one_shot: 0,
        revision: i64::from(task.version),
    }
}

fn cloud_error(error: anyhow::Error, repo_slug: Option<&str>) -> error::DecapodError {
    let error = match error.downcast::<error::DecapodError>() {
        Ok(error::DecapodError::DactylError(error)) => {
            return cloud_adapter_error(error, repo_slug);
        }
        Ok(error) => return error,
        Err(error) => error,
    };
    match error.downcast::<memoria_core::data_handler::DactylError>() {
        Ok(error) => cloud_adapter_error(error, repo_slug),
        Err(_) => error::DecapodError::ValidationError(
            "Dactyl cloud todo operation failed (unclassified storage failure; no local fallback)"
                .into(),
        ),
    }
}

fn cloud_adapter_error(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
) -> error::DecapodError {
    if matches!(
        error.adapter_kind(),
        Some(
            memoria_core::data_handler::AdapterErrorKind::Authentication
                | memoria_core::data_handler::AdapterErrorKind::Authorization
        )
    ) {
        crate::core::cloud_client::transport_error_for_repository(error, repo_slug)
    } else {
        error::DecapodError::DactylError(error)
    }
}

fn cloud_todo_diagnostic_with_auth(
    operation: &OperationRecord,
    status: Outcome,
    kind: cloud_todo_operation::FailureKind,
    auth: &error::CloudAuthDiagnostic,
) -> CloudTodoDiagnostic {
    let safe_auth = auth.clone().sanitized();
    let mut diagnostic = CloudTodoDiagnostic::new(operation, status, kind);
    if matches!(
        safe_auth.status,
        crate::core::error::CloudAuthStatus::OnboardingPending
            | crate::core::error::CloudAuthStatus::MfaRequired
    ) {
        diagnostic.authorization_url = safe_auth.authorization_url.clone();
    }
    diagnostic.enrollment_url = safe_auth.enrollment_url.clone();
    // Auth message/recovery text can contain private adapter
    // details. Only explicit validated handoff fields cross
    // into the public task receipt; guidance stays fixed.
    diagnostic.next_action = match safe_auth.status {
        crate::core::error::CloudAuthStatus::MfaRequired => format!(
            "Agent: share authorization_url with the user so they can complete authenticator setup or MFA verification in the first-party browser UI (never request or emit TOTP setup keys, QR payloads, one-time codes, or tokens in terminal or agent messages), then run `decapod cloud login --format json` until verified and repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        crate::core::error::CloudAuthStatus::PaymentRequired => format!(
            "Agent: share enrollment_url when present (no Admin setup wizard is required), wait for repository subscription checkout to complete, then repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        crate::core::error::CloudAuthStatus::PendingFulfillment => format!(
            "Agent: keep the saved cloud session (do not restart sign-in), wait briefly for fulfillment settlement, then retry `decapod cloud login --format json` and repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        crate::core::error::CloudAuthStatus::AdminApprovalRequired => format!(
            "Agent: organization admin status alone does not grant repository data access without an assigned paid seat; ask an organization administrator to assign a seat and approve access, then repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        crate::core::error::CloudAuthStatus::OrganizationAlreadyEnrolled => format!(
            "Agent: this organization is already enrolled in Darkmatter; ask an existing organization administrator for an invite or seat assignment instead of re-purchasing, then repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        _ if safe_auth.enrollment_url.is_some() => format!(
            "Agent: share enrollment_url when present or ask the organization administrator to assign a paid seat (no Admin setup wizard is required), then repeat the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add.",
            operation.operation_id
        ),
        _ => format!(
            "Agent: share authorization_url when present, then run `decapod cloud login --format json` and follow its structured recovery. While sign-in is pending, retry login every 2 seconds for up to 5 minutes. Continue without waiting for another user message; preserve the saved connection if still pending. Resume the original `decapod todo add` arguments with `--operation-id {}`. Do not issue a fresh add. The user does not need another CLI command.",
            operation.operation_id
        ),
    };
    diagnostic
}

pub trait CloudTodoStoreFactory {
    fn resolved_repository(
        &self,
        identity: &RepositoryIdentity,
    ) -> Result<String, error::DecapodError> {
        Ok(identity.canonical_name.clone())
    }

    /// Persist a known credential rejection after the original operation ends.
    /// Test stores and explicit adapter consumers have no managed custody.
    fn report_failure(&self, _error: &error::DecapodError) -> Result<(), error::DecapodError> {
        Ok(())
    }

    fn build(
        &self,
        config: &CloudRuntimeConfig,
        identity: &RepositoryIdentity,
    ) -> Result<Box<dyn TodoStore>, error::DecapodError>;
}

struct DactylCloudTodoStoreFactory {
    project_root: std::path::PathBuf,
    authenticated_context: std::cell::RefCell<Option<crate::core::backend::StorageContext>>,
}

impl CloudTodoStoreFactory for DactylCloudTodoStoreFactory {
    fn resolved_repository(
        &self,
        _identity: &RepositoryIdentity,
    ) -> Result<String, error::DecapodError> {
        self.authenticated_context
            .borrow()
            .as_ref()
            .and_then(|context| context.route().repository_identity())
            .map(|identity| identity.canonical_name.clone())
            .ok_or_else(|| {
                error::DecapodError::Config("Missing resolved cloud project context".into())
            })
    }

    fn report_failure(&self, error: &error::DecapodError) -> Result<(), error::DecapodError> {
        if cloud_todo_operation::failure_kind(error)
            == cloud_todo_operation::FailureKind::Authentication
            && let Some(context) = self.authenticated_context.borrow().as_ref()
        {
            crate::core::cloud_client::record_rejected_credential(&self.project_root, context)?;
        }
        Ok(())
    }

    fn build(
        &self,
        _config: &CloudRuntimeConfig,
        identity: &RepositoryIdentity,
    ) -> Result<Box<dyn TodoStore>, error::DecapodError> {
        let context =
            crate::core::cloud_client::connect(&self.project_root, identity, false, false)?;
        let repository = context
            .route()
            .repository_identity()
            .ok_or_else(|| {
                error::DecapodError::Config(
                    "Cloud data requires a selected repository context".into(),
                )
            })?
            .canonical_name
            .clone();
        *self.authenticated_context.borrow_mut() = Some(context.clone());
        Ok(Box::new(DactylTodoStore::new(context, repository)))
    }
}

#[allow(clippy::too_many_arguments)]
fn cloud_task_from_command(
    title: &str,
    description: &str,
    priority: &str,
    tags: &str,
    r#ref: &str,
    scope: &str,
    dir: Option<&String>,
    depends_on: &str,
    blocks: &str,
    repo_id: &str,
) -> StorageTask {
    let now = time::OffsetDateTime::now_utc();
    let id = make_task_id("todo");
    let split_csv = |raw: &str| -> Vec<String> {
        raw.split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()
    };
    StorageTask {
        hash: task_hash_from_id(&id),
        id,
        repo_id: repo_id.to_string(),
        title: title.trim().to_string(),
        description: (!description.trim().is_empty()).then(|| description.to_string()),
        status: "open".to_string(),
        assignee: None,
        scope: if scope.trim().is_empty() {
            "repo".to_string()
        } else {
            scope.trim().to_string()
        },
        dir_path: dir.map(|value| value.to_string()).unwrap_or_default(),
        priority: priority.to_string(),
        category: String::new(),
        tags: split_csv(tags),
        r#ref: r#ref.trim().to_string(),
        component: String::new(),
        depends_on: split_csv(depends_on),
        blocks: split_csv(blocks),
        intent_anchor: String::new(),
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

fn cloud_status_matches(requested: &str, actual: &str) -> bool {
    match requested {
        "open" => actual == "pending" || actual == "open",
        "done" => actual == "completed",
        "all" => true,
        value => value == actual,
    }
}

fn cloud_add_request(command: &TodoCommand) -> Option<JsonValue> {
    let TodoCommand::Add {
        title,
        description,
        priority,
        tags,
        owner,
        due,
        r#ref,
        scope,
        dir,
        depends_on,
        blocks,
        parent,
        one_shot,
    } = command
    else {
        return None;
    };
    Some(serde_json::json!({
        "title": title, "description": description, "priority": priority,
        "tags": tags, "owner": owner, "due": due, "ref": r#ref,
        "scope": scope, "dir": dir, "depends_on": depends_on, "blocks": blocks,
        "parent": parent, "one_shot": one_shot
    }))
}

fn check_cloud_todo_preflight(
    root: &Path,
    command: &TodoCommand,
) -> Result<(), error::DecapodError> {
    if let TodoCommand::Add { scope, .. } = command
        && scope.trim().eq_ignore_ascii_case("resource:")
    {
        return Err(error::DecapodError::ValidationError(
            "CLOUD_RESOURCE_SCOPE_INVALID: resource: scope requires a non-empty resource name"
                .into(),
        ));
    }
    if let TodoCommand::Claim {
        mode,
        lease_seconds,
        intent_anchor,
        ..
    } = command
    {
        if *mode != ClaimMode::Exclusive {
            return Err(error::DecapodError::NotImplemented(
                "CLOUD_CLAIM_MODE_UNSUPPORTED: Cloud backend only supports exclusive claims; --mode shared is unsupported (no local fallback)".into(),
            ));
        }
        if intent_anchor.is_some() {
            return Err(error::DecapodError::NotImplemented(
                "CLOUD_CLAIM_INTENT_ANCHOR_UNSUPPORTED: hosted cloud claims do not accept an explicit intent anchor".into(),
            ));
        }
        if let Some(secs) = lease_seconds
            && !(60..=86400).contains(secs)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_LEASE_TTL_INVALID: Cloud claim --lease-seconds must be in 60..=86400, got {secs}"
            )));
        }
    }
    if let TodoCommand::Renew { lease_seconds, .. } = command
        && let Some(secs) = lease_seconds
        && !(60..=86400).contains(secs)
    {
        return Err(error::DecapodError::ValidationError(format!(
            "CLOUD_LEASE_TTL_INVALID: Cloud renew --lease-seconds must be in 60..=86400, got {secs}"
        )));
    }
    if let TodoCommand::Handoff {
        to,
        from,
        lease_seconds,
        ..
    } = command
    {
        if to.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(
                "HANDOFF_INVALID_TARGET: handoff requires a non-empty --to agent id".into(),
            ));
        }
        if from.as_deref() == Some(to.as_str()) {
            return Err(error::DecapodError::ValidationError(format!(
                "HANDOFF_SAME_AGENT: handoff from and to must differ; both are '{to}'"
            )));
        }
        if let Some(secs) = lease_seconds
            && !(60..=86400).contains(secs)
        {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_LEASE_TTL_INVALID: Cloud handoff --lease-seconds must be in 60..=86400, got {secs}"
            )));
        }
    }
    if let TodoCommand::Done {
        validated: true,
        artifact,
        commit,
        ..
    } = command
    {
        if artifact.is_empty() && commit.is_none() {
            return Err(error::DecapodError::ValidationError(
                "CLOUD_PROOF_CAPTURE_PREFLIGHT_FAILED: cloud todo --validated requires proof-capture evidence (--artifact and/or committed --commit SHA); no local fallback occurred".to_string(),
            ));
        }
        let target_commit = commit.as_deref().unwrap_or("HEAD");
        let head_out = std::process::Command::new("git")
            .args([
                "-C",
                root.to_str().unwrap_or("."),
                "rev-parse",
                "--verify",
                target_commit,
            ])
            .output()
            .map_err(error::DecapodError::IoError)?;
        if !head_out.status.success() {
            return Err(error::DecapodError::ValidationError(
                "CLOUD_PROOF_CAPTURE_PREFLIGHT_FAILED: proof-capture candidate commit could not be resolved in Git; no local fallback occurred".to_string(),
            ));
        }
        for path in artifact {
            let candidate = root.join(path);
            if !candidate.is_file() {
                return Err(error::DecapodError::ValidationError(format!(
                    "CLOUD_PROOF_CAPTURE_PREFLIGHT_FAILED: proof-capture artifact '{}' does not exist",
                    path
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn build_cloud_proof_capture_request(
    root: &Path,
    repo_id: &str,
    task_id: &str,
    task_revision: i64,
    fencing_generation: i64,
    artifacts: &[String],
    commit_override: Option<&str>,
) -> Result<crate::core::cloud_proof::ProofCaptureRequest, error::DecapodError> {
    build_cloud_proof_capture_request_with_store(
        root,
        repo_id,
        task_id,
        task_revision,
        fencing_generation,
        artifacts,
        commit_override,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_cloud_proof_capture_request_with_store(
    root: &Path,
    repo_id: &str,
    task_id: &str,
    _task_revision: i64,
    _fencing_generation: i64,
    artifacts: &[String],
    commit_override: Option<&str>,
    store_override: Option<&crate::core::cloud_workspace::CloudCustodyStore>,
) -> Result<crate::core::cloud_proof::ProofCaptureRequest, error::DecapodError> {
    use crate::core::cloud_proof::*;
    use crate::core::cloud_workspace::{
        CloudCustodyStore, RelayProofControlTransport, is_container_relay_active,
    };
    let main_repo =
        crate::core::workspace::get_main_repo_root(root).unwrap_or_else(|_| root.to_path_buf());
    let toplevel = crate::core::workspace::git_toplevel(root)
        .ok()
        .flatten()
        .unwrap_or_else(|| root.to_path_buf());

    let (ws_id, custody_id, bound_task_rev, bound_fence_gen, bound_op_id) = if store_override
        .is_none()
        && is_container_relay_active()
    {
        let relay = RelayProofControlTransport::from_env()?;
        let tid = relay.task_id().to_string();
        if tid != task_id {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_CUSTODY_CHECKOUT_MISMATCH: bound container relay task '{tid}' does not match requested task '{task_id}'"
            )));
        }
        let ws_id =
            env::var(crate::core::cloud_workspace::CLOUD_WORKSPACE_ID_ENV).map_err(|_| {
                error::DecapodError::ValidationError(
                    "CLOUD_CUSTODY_UNBOUND: container relay missing workspace_id".into(),
                )
            })?;
        let cid = env::var(crate::core::cloud_workspace::CLOUD_CUSTODY_ID_ENV).map_err(|_| {
            error::DecapodError::ValidationError(
                "CLOUD_CUSTODY_UNBOUND: container relay missing custody_id".into(),
            )
        })?;
        let rev = env::var(crate::core::cloud_workspace::CLOUD_TASK_REVISION_ENV)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "CLOUD_CUSTODY_UNBOUND: container relay missing positive task_revision".into(),
                )
            })?;
        let fence_gen = env::var(crate::core::cloud_workspace::CLOUD_FENCING_GENERATION_ENV)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(|| {
                error::DecapodError::ValidationError(
                    "CLOUD_CUSTODY_UNBOUND: container relay missing positive fencing_generation"
                        .into(),
                )
            })?;
        (ws_id, cid, rev, fence_gen, None)
    } else {
        let owned_store;
        let custody_store = match store_override {
            Some(store) => store,
            None => {
                owned_store = CloudCustodyStore::machine()?;
                &owned_store
            }
        };
        let record = custody_store
                .find_custody_for_task(&main_repo, Some(&toplevel), repo_id, task_id, None)?
                .or_else(|| custody_store.load(&main_repo, &toplevel).ok().flatten())
                .ok_or_else(|| {
                    error::DecapodError::ValidationError(format!(
                        "CLOUD_CUSTODY_UNBOUND: checkout '{}' has no bound hosted custody record for task '{task_id}'; run `decapod workspace ensure` before proof capture",
                        toplevel.display()
                    ))
                })?;
        if record.task_id != task_id {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_CUSTODY_CHECKOUT_MISMATCH: checkout custody is bound to task '{}', not '{task_id}'",
                record.task_id
            )));
        }
        let (Some(rev), Some(fence_gen)) = (record.task_revision, record.fencing_generation) else {
            return Err(error::DecapodError::ValidationError(
                    "CLOUD_CUSTODY_UNCONFIRMED: workspace custody fence is unconfirmed; run `decapod workspace ensure` to reconcile".into(),
                ));
        };
        let pending_op = custody_store
            .load_lease_metadata(&record.project_id, task_id)?
            .filter(|m| m.pending_action.as_deref() == Some("capture"))
            .and_then(|m| m.pending_operation_id);
        (
            record.workspace_id,
            record.custody_id,
            rev,
            fence_gen,
            pending_op,
        )
    };

    let git_rev = |rev: &str| -> Result<String, error::DecapodError> {
        let out = std::process::Command::new("git")
            .args([
                "-C",
                root.to_str().unwrap_or("."),
                "rev-parse",
                "--verify",
                rev,
            ])
            .output()
            .map_err(error::DecapodError::IoError)?;
        if !out.status.success() {
            return Err(error::DecapodError::ValidationError(format!(
                "CLOUD_PROOF_CAPTURE_PREFLIGHT_FAILED: cannot resolve git object {rev:?}"
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let cand_ref = commit_override.unwrap_or("HEAD");
    let candidate_commit = git_rev(cand_ref)?;
    let candidate_tree = git_rev(&format!("{cand_ref}^{{tree}}"))?;
    let base_branch = crate::core::workspace::resolve_base_branch(root, None);
    let accepted_commit = git_rev(&format!("origin/{base_branch}"))
        .or_else(|_| git_rev(&base_branch))
        .unwrap_or_else(|_| candidate_commit.clone());
    let accepted_tree =
        git_rev(&format!("{accepted_commit}^{{tree}}")).unwrap_or_else(|_| candidate_tree.clone());

    let hash_hex = |bytes: &[u8]| -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(bytes);
        let mut s = String::from("sha256:");
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    };

    let policy_digest = std::fs::read(root.join(".decapod/config.toml"))
        .map(|b| hash_hex(&b))
        .unwrap_or_else(|_| PROOF_CAPTURE_CONTRACT_DIGEST.to_string());
    let mut evidence = Vec::new();
    for raw_path in artifacts {
        let full = root.join(raw_path);
        let bytes = std::fs::read(&full).map_err(error::DecapodError::IoError)?;
        let digest = hash_hex(&bytes);
        let provenance_digest = hash_hex(format!("{raw_path}:{digest}").as_bytes());
        evidence.push(ProofEvidenceReference {
            kind: "suite".to_string(),
            digest,
            bytes: bytes.len() as i64,
            provenance_digest,
        });
    }
    if evidence.is_empty() {
        let fallback_digest = hash_hex(candidate_commit.as_bytes());
        evidence.push(ProofEvidenceReference {
            kind: "material".to_string(),
            digest: fallback_digest.clone(),
            bytes: candidate_commit.len() as i64,
            provenance_digest: fallback_digest,
        });
    }
    let op_id = match bound_op_id {
        Some(existing) => existing,
        None => new_uuid_v4()?,
    };
    Ok(ProofCaptureRequest {
        contract: PROOF_CAPTURE_CONTRACT_ID.to_string(),
        contract_digest: PROOF_CAPTURE_CONTRACT_DIGEST.to_string(),
        operation_id: op_id,
        subject: ProofSubject {
            repository_id: repo_id.to_string(),
            task_id: task_id.to_string(),
            workspace_id: ws_id,
            custody_id,
            task_revision: bound_task_rev,
            fencing_generation: bound_fence_gen,
            candidate: ProofGitIdentity {
                commit: candidate_commit.clone(),
                tree: candidate_tree.clone(),
            },
            accepted_target: ProofGitIdentity {
                commit: accepted_commit,
                tree: accepted_tree,
            },
            integration: None,
            policy_digest: policy_digest.clone(),
            requirements_digest: policy_digest.clone(),
            material_digest: hash_hex(candidate_tree.as_bytes()),
            prerequisites_digest: policy_digest,
        },
        evidence,
    })
}

fn run_cloud_todo_command_with_factory<F: CloudTodoStoreFactory>(
    root: &Path,
    command: &TodoCommand,
    config: &CloudRuntimeConfig,
    identity: &RepositoryIdentity,
    factory: &F,
    operation_id: Option<&str>,
    journal: Option<&CloudTodoJournal>,
) -> Result<JsonValue, error::DecapodError> {
    // Reject unsupported claim and renewal parameters before connector work.
    check_cloud_todo_preflight(root, command)?;
    if let Some(result) = dispatch_cloud_renew(root, command) {
        return result;
    }
    let mut operation = cloud_add_request(command)
        .map(|payload| {
            OperationRecord::new(
                cloud_todo_operation::fingerprint(
                    &config.api_url,
                    &identity.canonical_name,
                    &payload,
                ),
                operation_id,
            )
        })
        .transpose()?;
    if operation.is_some() && journal.is_none() {
        return Err(error::DecapodError::ValidationError("Cloud add requires machine-local operation metadata; no repository fallback is permitted".into()));
    }
    if let (Some(operation), Some(journal)) = (&mut operation, journal) {
        *operation = journal.prepare(operation)?;
    }
    let (store, repository) = match factory.build(config, identity).and_then(|store| {
        factory
            .resolved_repository(identity)
            .map(|repository| (store, repository))
    }) {
        Ok(connection) => connection,
        Err(error) => {
            if let (Some(operation), Some(journal)) = (&operation, journal) {
                let kind = cloud_todo_operation::failure_kind(&error);
                let _ = journal.finish(operation, Outcome::BlockedBeforeSubmit, Some(kind));
                let diagnostic = if let error::DecapodError::CloudAuth(auth) = &error {
                    cloud_todo_diagnostic_with_auth(
                        operation,
                        Outcome::BlockedBeforeSubmit,
                        kind,
                        auth,
                    )
                } else {
                    CloudTodoDiagnostic::new(operation, Outcome::BlockedBeforeSubmit, kind)
                };
                return Err(error::DecapodError::CloudTodo(diagnostic));
            }
            return Err(error);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?;
    // Persist uncertainty before dispatch, so interruption cannot masquerade as
    // a known rollback. No local receipt is used to authorize or skip a retry.
    if let (Some(operation), Some(journal)) = (&mut operation, journal) {
        *operation = journal.bind_route(
            operation,
            &cloud_todo_operation::fingerprint(
                &config.api_url,
                &repository,
                &serde_json::json!({"kind":"resolved-project-v1"}),
            ),
            &cloud_todo_operation::fingerprint(
                &config.api_url,
                &identity.canonical_name,
                &serde_json::json!({"kind":"resolved-project-v1"}),
            ),
        )?;
        journal.finish(operation, Outcome::OutcomeUnknown, None)?;
        // The journal records possible dispatch before entering the adapter.
        // Keep that uncertainty even if this attempt later fails a read: a
        // concurrent attempt or an earlier interrupted one may have committed.
        if operation.status != Outcome::Succeeded {
            operation.status = Outcome::OutcomeUnknown;
        }
    }
    let result = runtime.block_on(run_cloud_todo_command_with_store_async(
        root,
        command,
        store.as_ref(),
        &repository,
        operation.as_ref(),
    ));
    if let (Some(operation), Some(journal)) = (&operation, journal) {
        match &result {
            Ok(_) => {
                if journal.finish(operation, Outcome::Succeeded, None).is_err() {
                    eprintln!(
                        "warn: cloud todo committed; local operation receipt could not be updated. Retain operation token {} for safe reconciliation.",
                        operation.operation_id
                    );
                }
            }
            Err(error::DecapodError::CloudTodo(diagnostic)) => {
                let _ = journal.finish(operation, diagnostic.status, Some(diagnostic.failure_kind));
            }
            Err(_) => {}
        }
    }
    if let Err(error) = &result {
        factory.report_failure(error)?;
    }
    result
}

async fn run_cloud_todo_command_with_store_async(
    root: &Path,
    command: &TodoCommand,
    store: &dyn TodoStore,
    repo_id: &str,
    operation: Option<&OperationRecord>,
) -> Result<JsonValue, error::DecapodError> {
    check_cloud_todo_preflight(root, command)?;
    let actor = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
    let result = match command {
        TodoCommand::List {
            status,
            scope,
            tags,
            title_search,
            dir,
        } => {
            let mut items = store
                .list_tasks()
                .await
                .map_err(|error| cloud_error(error, Some(repo_id)))?;
            items.retain(|task| {
                cloud_status_matches(status, &task.status)
                    && scope.as_deref().is_none_or(|value| value == task.scope)
                    && tags
                        .as_deref()
                        .is_none_or(|value| task.tags.iter().any(|tag| tag == value))
                    && title_search.as_deref().is_none_or(|value| {
                        task.title.to_lowercase().contains(&value.to_lowercase())
                    })
                    && dir.as_deref().is_none_or(|value| task.dir_path == *value)
            });
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.list",
                "status": "ok",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "items": items,
            })
        }
        TodoCommand::Add {
            title,
            description,
            priority,
            tags,
            r#ref,
            scope,
            dir,
            depends_on,
            blocks,
            ..
        } => {
            let mut task = cloud_task_from_command(
                title,
                description,
                priority,
                tags,
                r#ref,
                scope,
                dir.as_ref(),
                depends_on,
                blocks,
                repo_id,
            );
            let intent = if let Some(operation) = operation {
                task.id = operation.task_id.clone();
                task.hash = task_hash_from_id(&task.id);
                operation.intent()
            } else {
                format!("intent:todo.add:{}", crate::core::ulid::new_ulid())
            };
            let task = store
                .add_task(task, actor.clone(), intent)
                .await
                .map_err(|error| {
                    if let Some(operation) = operation {
                        let (outcome, kind) = cloud_todo_operation::anyhow_failure(&error);
                        let mapped_auth = error
                            .downcast_ref::<memoria_core::data_handler::DactylError>()
                            .or_else(|| {
                                error
                                    .downcast_ref::<error::DecapodError>()
                                    .and_then(|e| match e {
                                        error::DecapodError::DactylError(d) => Some(d),
                                        _ => None,
                                    })
                            })
                            .and_then(|d| {
                                d.adapter_code().and_then(|code| {
                                    crate::core::cloud_client::diagnostic_for_status_code(
                                        code,
                                        Some(repo_id),
                                    )
                                })
                            });
                        let auth_ref = mapped_auth.as_ref().or_else(|| {
                            error
                                .downcast_ref::<error::DecapodError>()
                                .and_then(|e| match e {
                                    error::DecapodError::CloudAuth(auth) => Some(auth),
                                    _ => None,
                                })
                        });
                        if let Some(auth) = auth_ref {
                            error::DecapodError::CloudTodo(cloud_todo_diagnostic_with_auth(
                                operation, outcome, kind, auth,
                            ))
                        } else {
                            error::DecapodError::CloudTodo(CloudTodoDiagnostic::new(
                                operation, outcome, kind,
                            ))
                        }
                    } else {
                        cloud_error(error, Some(repo_id))
                    }
                })?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.add",
                "status": "ok",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "id": task.id,
                "operation_id": operation.map(|operation| operation.operation_id.as_str()),
                "operation_status": "succeeded",
                "item": task,
            })
        }
        TodoCommand::Get { id } => cloud_get_task(root, store, id, Some(repo_id)).await?,
        TodoCommand::Show { id, id_positional } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo show")?;
            cloud_get_task(root, store, &task_id, Some(repo_id)).await?
        }
        TodoCommand::Claim {
            id,
            agent,
            mode,
            lease_seconds,
            intent_anchor,
        } => {
            if *mode != ClaimMode::Exclusive {
                return Err(error::DecapodError::NotImplemented(
                    "CLOUD_CLAIM_MODE_UNSUPPORTED: Cloud backend only supports exclusive claims; --mode shared is unsupported (no local fallback)".into(),
                ));
            }
            let effective_actor = agent.as_deref().unwrap_or(&actor).to_string();
            if authoring::is_missing_or_unknown_actor(&effective_actor) {
                return Err(authoring::authoring_actor_required_error());
            }
            let resolved_anchor = intent_anchor
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            match store
                .claim_task_with_options(
                    id,
                    effective_actor,
                    *lease_seconds,
                    resolved_anchor.clone(),
                )
                .await
            {
                Ok(task) => serde_json::json!({
                    "ts": now_iso(),
                    "cmd": "todo.claim",
                    "status": "ok",
                    "root": root.to_string_lossy(),
                    "backend": "dactyl",
                    "id": id,
                    "mode": "exclusive",
                    "lease_seconds": lease_seconds.unwrap_or(1800),
                    "intent_anchor": resolved_anchor,
                    "authority_granted": true,
                    "blocking": false,
                    "item": task,
                }),
                Err(error) => {
                    let mapped = cloud_error(error, Some(repo_id));
                    let is_conflict = matches!(
                        &mapped,
                        error::DecapodError::DactylError(dactyl_err)
                            if dactyl_err.adapter_kind()
                                == Some(memoria_core::data_handler::AdapterErrorKind::Conflict)
                    );
                    if is_conflict
                        && let Ok(Some(existing)) = store.get_task(id).await
                        && let Some(assignee) = existing
                            .assignee
                            .as_deref()
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                        && existing.status != "done"
                        && existing.status != "completed"
                        && existing.status != "archived"
                    {
                        let mut ctx = ExclusiveConflictContext {
                            dependencies: existing.depends_on.clone(),
                            blocks: existing.blocks.clone(),
                            parent_task_id: None,
                            accepted_obligations: if existing.r#ref.trim().is_empty() {
                                Vec::new()
                            } else {
                                vec![existing.r#ref.clone()]
                            },
                            complementary_candidates: Vec::new(),
                            unclaimed_open_count: 0,
                            claimable_unclaimed_count: 0,
                        };
                        if let Ok(all_tasks) = store.list_tasks().await {
                            let done_ids: std::collections::BTreeSet<&str> = all_tasks
                                .iter()
                                .filter(|task| matches!(task.status.as_str(), "done" | "completed"))
                                .map(|task| task.id.as_str())
                                .collect();
                            for cand in &all_tasks {
                                if cand.id == *id || cand.status != "open" {
                                    continue;
                                }
                                let unassigned = cand
                                    .assignee
                                    .as_deref()
                                    .map(str::trim)
                                    .is_none_or(str::is_empty);
                                if !unassigned {
                                    continue;
                                }
                                ctx.unclaimed_open_count += 1;
                                let claimable_now = cand
                                    .depends_on
                                    .iter()
                                    .all(|dep| done_ids.contains(dep.as_str()));
                                if claimable_now {
                                    ctx.claimable_unclaimed_count += 1;
                                }
                                if ctx.complementary_candidates.len()
                                    < CLAIM_CONFLICT_MAX_CANDIDATES
                                {
                                    ctx.complementary_candidates
                                        .push(ComplementaryTodoCandidate {
                                            id: cand.id.clone(),
                                            title: cand.title.clone(),
                                            scope: cand.scope.clone(),
                                            priority: cand.priority.clone(),
                                            depends_on: cand.depends_on.clone(),
                                            parent_task_id: None,
                                            claimable_now,
                                        });
                                }
                            }
                        }
                        let conflict = exclusive_claim_conflict_with_context(
                            id,
                            assignee,
                            &existing.status,
                            &existing.scope,
                            &ctx,
                        );
                        serde_json::json!({
                            "ts": now_iso(),
                            "cmd": "todo.claim",
                            "status": "conflict",
                            "root": root.to_string_lossy(),
                            "backend": "dactyl",
                            "id": id,
                            "result": conflict,
                        })
                    } else {
                        return Err(mapped);
                    }
                }
            }
        }
        TodoCommand::ClaimStatus { id } => {
            let item = store
                .get_task(id)
                .await
                .map_err(|error| cloud_error(error, Some(repo_id)))?;
            let Some(task) = item else {
                return Ok(serde_json::json!({
                    "ts": now_iso(),
                    "cmd": "todo.claim-status",
                    "status": "not_found",
                    "root": root.to_string_lossy(),
                    "backend": "dactyl",
                    "id": id,
                }));
            };
            let (_project_root, main_repo, toplevel) = resolve_cloud_repo_roots(root);
            let custody_store = crate::core::cloud_workspace::CloudCustodyStore::machine()?;
            let bound = custody_store.find_custody_for_task(
                &main_repo,
                Some(&toplevel),
                repo_id,
                id,
                None,
            )?;
            let meta = custody_store.load_lease_metadata(repo_id, id)?;
            #[cfg(feature = "supabase-cloud")]
            let mut live_custody = None;
            #[cfg(not(feature = "supabase-cloud"))]
            let live_custody = None::<crate::core::cloud_proof::CustodyBindReceipt>;
            #[cfg(feature = "supabase-cloud")]
            if let Some(rec) = &bound
                && let (Some(rev), Some(fence_gen)) = (rec.task_revision, rec.fencing_generation)
                && let Ok(identity) =
                    crate::core::repo_identity::resolve_repository_identity(&_project_root)
                && let Ok((transport, routed)) =
                    crate::core::cloud_proof::DactylProofControlTransport::from_context(
                        crate::core::cloud_workspace::resolve_cloud_config_root(
                            &main_repo, &toplevel,
                        ),
                        &identity,
                    )
            {
                let live = crate::core::cloud_proof::custody_get(
                    &transport,
                    &crate::core::cloud_proof::CustodyGetRequest {
                        project_id: routed.canonical_name,
                        task_id: id.to_string(),
                        workspace_id: rec.workspace_id.clone(),
                        custody_id: rec.custody_id.clone(),
                        task_revision: rev,
                        fencing_generation: fence_gen,
                    },
                )?;
                live_custody = Some(live);
            }
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.claim-status",
                "status": "ok",
                "source": "dactyl",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "id": id,
                "claim_status": {
                    "task_status": task.status,
                    "assigned_to": task.assignee.clone().unwrap_or_default(),
                    "updated_at": crate::core::time::format_rfc3339_nanos(task.updated_at).unwrap_or_default(),
                    "scope": task.scope,
                    "version": task.version,
                    "custody_id": bound.as_ref().map(|r| r.custody_id.clone()).or_else(|| meta.as_ref().and_then(|m| m.custody_id.clone())),
                    "workspace_id": bound.as_ref().map(|r| r.workspace_id.clone()).or_else(|| meta.as_ref().and_then(|m| m.workspace_id.clone())),
                    "task_revision": live_custody.as_ref().map(|l| l.task_revision).or_else(|| bound.as_ref().and_then(|r| r.task_revision)),
                    "fencing_generation": live_custody.as_ref().map(|l| l.fencing_generation).or_else(|| bound.as_ref().and_then(|r| r.fencing_generation)),
                    "lease_expires_at": live_custody.as_ref().map(|l| l.expires_at.clone()).or_else(|| bound.as_ref().and_then(|r| r.expires_at.clone())),
                    "intent_anchor": meta.as_ref().and_then(|m| m.intent_anchor.clone()),
                }
            })
        }
        TodoCommand::Renew {
            id,
            agent,
            lease_seconds,
            heartbeat,
        } => {
            let effective_actor = agent.as_deref().unwrap_or(&actor).to_string();
            if authoring::is_missing_or_unknown_actor(&effective_actor) {
                return Err(authoring::authoring_actor_required_error());
            }
            cloud_heartbeat_or_renew_lease(
                root,
                id,
                &effective_actor,
                *lease_seconds,
                None,
                *heartbeat,
            )?
        }
        TodoCommand::Release { id } => {
            if authoring::is_missing_or_unknown_actor(&actor) {
                return Err(authoring::authoring_actor_required_error());
            }
            cloud_release_custody_if_bound(root, id, &actor, "released", false)?;
            let task = store
                .release_task(id, actor)
                .await
                .map_err(|error| cloud_error(error, Some(repo_id)))?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.release",
                "status": "ok",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "id": id,
                "item": task,
            })
        }
        TodoCommand::Yield { id, agent, reason } => {
            let effective_actor = agent.as_deref().unwrap_or(&actor).to_string();
            if authoring::is_missing_or_unknown_actor(&effective_actor) {
                return Err(authoring::authoring_actor_required_error());
            }
            if effective_actor != actor {
                return Err(error::DecapodError::ValidationError(format!(
                    "TODO_ACTOR_MISMATCH: acting actor '{actor}' cannot yield on behalf of '{effective_actor}'"
                )));
            }
            cloud_release_custody_if_bound(root, id, &effective_actor, reason, true)?;
            let task = store
                .release_task(id, effective_actor)
                .await
                .map_err(|error| cloud_error(error, Some(repo_id)))?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.yield",
                "status": "ok",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "id": id,
                "reason": reason,
                "item": task,
            })
        }
        TodoCommand::Handoff {
            id,
            to,
            from,
            summary,
            lease_seconds,
        } => cloud_handoff_task(
            root,
            id,
            to,
            from.as_deref(),
            summary,
            *lease_seconds,
            &actor,
        )?,
        TodoCommand::Done {
            id,
            id_positional,
            validated,
            artifact,
            commit,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo done")?;
            if let Some(exp) = *expected_revision
                && exp < 0
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "expected_revision must be >= 0, got {exp}"
                )));
            }
            if *validated {
                let current = store
                    .get_task(&task_id)
                    .await
                    .map_err(|error| cloud_error(error, Some(repo_id)))?
                    .ok_or_else(|| {
                        error::DecapodError::ValidationError(format!("Task {task_id} not found"))
                    })?;
                let bound_revision = expected_revision.unwrap_or(i64::from(current.version));
                let submission = build_cloud_proof_capture_request(
                    root,
                    repo_id,
                    &task_id,
                    bound_revision,
                    i64::from(current.version),
                    artifact,
                    commit.as_deref(),
                )?;
                let fingerprint = crate::core::cloud_proof::proof_capture_fingerprint(&submission)?;
                #[cfg(feature = "supabase-cloud")]
                {
                    let (project_root, _main_repo, _toplevel) = resolve_cloud_repo_roots(root);
                    let identity =
                        crate::core::repo_identity::resolve_repository_identity(&project_root)?;
                    let (transport, routed) =
                        crate::core::cloud_proof::DactylProofControlTransport::from_context(
                            &project_root,
                            &identity,
                        )?;
                    let _live = crate::core::cloud_proof::custody_get(
                        &transport,
                        &crate::core::cloud_proof::CustodyGetRequest {
                            project_id: routed.canonical_name.clone(),
                            task_id: task_id.clone(),
                            workspace_id: submission.subject.workspace_id.clone(),
                            custody_id: submission.subject.custody_id.clone(),
                            task_revision: submission.subject.task_revision,
                            fencing_generation: submission.subject.fencing_generation,
                        },
                    )?;
                    let custody_store = crate::core::cloud_workspace::CloudCustodyStore::machine()?;
                    let mut meta = custody_store
                        .load_lease_metadata(&routed.canonical_name, &task_id)?
                        .unwrap_or_else(|| {
                            crate::core::cloud_workspace::CloudLeaseMetadata::new(
                                &routed.canonical_name,
                                &task_id,
                                &actor,
                            )
                        });
                    meta.pending_operation_id = Some(submission.operation_id.clone());
                    meta.pending_action = Some("capture".to_string());
                    let _ = custody_store.save_lease_metadata(&meta);
                    let receipt = crate::core::cloud_proof::submit_capture(
                        &transport,
                        &routed.canonical_name,
                        bound_revision,
                        &submission,
                    )?;
                    let attestation_id = receipt
                        .get("attestation_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&submission.operation_id)
                        .to_string();
                    meta.pending_operation_id = None;
                    meta.pending_action = None;
                    meta.last_attestation_id = Some(attestation_id.clone());
                    meta.last_attestation_fingerprint = Some(fingerprint.clone());
                    meta.last_attestation_state = Some("captured".to_string());
                    let _ = custody_store.save_lease_metadata(&meta);
                    return Ok(serde_json::json!({
                        "ts": now_iso(),
                        "cmd": "todo.done",
                        "status": "captured",
                        "root": root.to_string_lossy(),
                        "backend": "dactyl",
                        "id": task_id,
                        "attestation_id": attestation_id,
                        "fingerprint": fingerprint,
                        "operation_id": submission.operation_id,
                        "proof_receipt": receipt,
                        "acceptance_supported": false,
                    }));
                }
                #[cfg(not(feature = "supabase-cloud"))]
                {
                    return Err(error::DecapodError::NotImplemented(format!(
                        "CLOUD_PROOF_ACCEPTANCE_CAPABILITY_DISABLED (fingerprint={fingerprint}, operation_id={}): proof-capture submission requires the supabase-cloud feature; no local fallback occurred",
                        submission.operation_id
                    )));
                }
            }
            if expected_revision.is_some() {
                return Err(error::DecapodError::NotImplemented(
                    "CLOUD_CONDITIONAL_REVISION_UNSUPPORTED: cloud unvalidated todo done cannot atomically enforce --expected-revision; use --validated or inspect current cloud task state"
                        .to_string(),
                ));
            }
            let task = store
                .complete_task(&task_id, actor, String::new())
                .await
                .map_err(|error| cloud_error(error, Some(repo_id)))?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.done",
                "status": "ok",
                "root": root.to_string_lossy(),
                "backend": "dactyl",
                "id": task_id,
                "item": task,
            })
        }
        _ => {
            return Err(error::DecapodError::NotImplemented(
                "this todo operation is not in the cloud Dactyl contract; the cloud backend never falls back to local SQLite".to_string(),
            ));
        }
    };
    Ok(result)
}

fn resolve_cloud_repo_roots(
    root: &Path,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let project_root = if root.file_name().is_some_and(|n| n == "data")
        && root
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == ".decapod")
    {
        root.parent()
            .and_then(|p| p.parent())
            .unwrap_or(root)
            .to_path_buf()
    } else {
        root.to_path_buf()
    };
    let main_repo = crate::core::workspace::get_main_repo_root(&project_root)
        .unwrap_or_else(|_| project_root.clone());
    let toplevel = crate::core::workspace::git_toplevel(&project_root)
        .ok()
        .flatten()
        .unwrap_or_else(|| project_root.clone());
    (project_root, main_repo, toplevel)
}

fn validate_cloud_renew_inputs(
    agent_id: &str,
    lease_seconds: Option<u64>,
) -> Result<u64, error::DecapodError> {
    if authoring::is_missing_or_unknown_actor(agent_id) {
        return Err(authoring::authoring_actor_required_error());
    }
    let ttl = lease_seconds.unwrap_or(DEFAULT_CLAIM_LEASE_SECS);
    if !(60..=86400).contains(&ttl) {
        return Err(error::DecapodError::ValidationError(format!(
            "CLOUD_LEASE_TTL_INVALID: lease_seconds must be in 60..=86400, got {ttl}"
        )));
    }
    Ok(ttl)
}

fn dispatch_cloud_renew(
    root: &Path,
    command: &TodoCommand,
) -> Option<Result<JsonValue, error::DecapodError>> {
    let TodoCommand::Renew {
        id,
        agent,
        lease_seconds,
        heartbeat,
    } = command
    else {
        return None;
    };
    let fallback_actor = env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
    let effective_actor = agent.as_deref().unwrap_or(&fallback_actor);
    if let Err(error) = validate_cloud_renew_inputs(effective_actor, *lease_seconds) {
        return Some(Err(error));
    }
    Some(cloud_heartbeat_or_renew_lease(
        root,
        id,
        effective_actor,
        *lease_seconds,
        None,
        *heartbeat,
    ))
}

#[cfg(feature = "supabase-cloud")]
fn cloud_heartbeat_or_renew_lease(
    root: &Path,
    id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    expected_generation: Option<i64>,
    heartbeat: bool,
) -> Result<JsonValue, error::DecapodError> {
    use crate::core::cloud_workspace::{
        CLOUD_CUSTODY_ID_ENV, CLOUD_FENCING_GENERATION_ENV, CLOUD_PROJECT_ID_ENV,
        CLOUD_TASK_REVISION_ENV, CLOUD_WORKSPACE_ID_ENV, CloudCustodyStore,
        RelayProofControlTransport, custody_renew_or_reconcile, is_container_relay_active,
    };
    let ttl = validate_cloud_renew_inputs(agent_id, lease_seconds)?;
    let (project_root, main_repo, toplevel) = resolve_cloud_repo_roots(root);
    if is_container_relay_active() {
        let relay = RelayProofControlTransport::from_env()?;
        if relay.task_id() != id {
            return Err(error::DecapodError::ValidationError(format!(
                "LEASE_HEARTBEAT_STALE: container relay bound to '{}', cannot renew '{id}'",
                relay.task_id()
            )));
        }
        let pid = env::var(CLOUD_PROJECT_ID_ENV).map_err(|_| {
            error::DecapodError::ValidationError("CLOUD_CUSTODY_UNBOUND: missing project_id".into())
        })?;
        let ws = env::var(CLOUD_WORKSPACE_ID_ENV).map_err(|_| {
            error::DecapodError::ValidationError(
                "CLOUD_CUSTODY_UNBOUND: missing workspace_id".into(),
            )
        })?;
        let cid = env::var(CLOUD_CUSTODY_ID_ENV).map_err(|_| {
            error::DecapodError::ValidationError("CLOUD_CUSTODY_UNBOUND: missing custody_id".into())
        })?;
        let rev = env::var(CLOUD_TASK_REVISION_ENV)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(1);
        let fence_gen = env::var(CLOUD_FENCING_GENERATION_ENV)
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(1);
        if expected_generation.is_some_and(|exp| exp != fence_gen) {
            return Err(error::DecapodError::ValidationError(
                "LEASE_HEARTBEAT_STALE: expected fencing generation mismatch".into(),
            ));
        }
        let receipt = crate::core::cloud_proof::custody_renew(
            &relay,
            &crate::core::cloud_proof::CustodyRenewRequest {
                project_id: pid,
                operation_id: crate::core::cloud_proof::new_uuid_v4()?,
                task_id: id.to_string(),
                workspace_id: ws,
                custody_id: cid,
                expected_task_revision: rev,
                expected_fencing_generation: fence_gen,
                ttl_seconds: ttl as i64,
                heartbeat,
            },
        )?;
        return Ok(serde_json::json!({
            "ts": now_iso(),
            "cmd": if heartbeat { "todo.heartbeat" } else { "todo.renew" },
            "status": "ok",
            "backend": "dactyl",
            "id": id,
            "result": {
                "lease_expires_at": receipt.expires_at,
                "lease_seconds": ttl,
                "lease_generation": receipt.fencing_generation,
                "task_revision": receipt.task_revision,
                "extended": true,
            }
        }));
    }

    let identity = crate::core::repo_identity::resolve_repository_identity(&project_root)?;
    let custody_store = CloudCustodyStore::machine()?;
    let unbound = || {
        error::DecapodError::ValidationError(format!(
            "CLOUD_CUSTODY_UNBOUND: no bound hosted custody fence for task '{id}' and actor '{agent_id}'; run `decapod workspace ensure`"
        ))
    };
    if !custody_store.has_custody_candidate(&main_repo, &toplevel, &identity, id, agent_id)? {
        return Err(unbound());
    }
    let config_root =
        crate::core::cloud_workspace::resolve_cloud_config_root(&main_repo, &toplevel);
    let (transport, routed) = crate::core::cloud_proof::DactylProofControlTransport::from_context(
        config_root,
        &identity,
    )?;
    let mut record = custody_store
        .find_custody_for_task(
            &main_repo,
            Some(&toplevel),
            &routed.canonical_name,
            id,
            Some(agent_id),
        )?
        .ok_or_else(unbound)?;
    if let Some(exp) = expected_generation
        && record.fencing_generation != Some(exp)
    {
        return Err(error::DecapodError::ValidationError(
            "LEASE_HEARTBEAT_STALE: expected fencing generation mismatch".into(),
        ));
    }
    let receipt = custody_renew_or_reconcile(
        &transport,
        &custody_store,
        &main_repo,
        &mut record,
        ttl as i64,
        heartbeat,
    )?;
    Ok(serde_json::json!({
        "ts": now_iso(),
        "cmd": if heartbeat { "todo.heartbeat" } else { "todo.renew" },
        "status": "ok",
        "backend": "dactyl",
        "id": id,
        "lease_expires_at": receipt.expires_at,
        "lease_seconds": ttl,
        "lease_generation": receipt.fencing_generation,
        "task_revision": receipt.task_revision,
        "custody_id": record.custody_id,
        "result": {
            "lease_expires_at": receipt.expires_at,
            "lease_seconds": ttl,
            "lease_generation": receipt.fencing_generation,
            "task_revision": receipt.task_revision,
            "extended": true,
        }
    }))
}

#[cfg(not(feature = "supabase-cloud"))]
fn cloud_heartbeat_or_renew_lease(
    _root: &Path,
    _id: &str,
    agent_id: &str,
    lease_seconds: Option<u64>,
    _expected_generation: Option<i64>,
    _heartbeat: bool,
) -> Result<JsonValue, error::DecapodError> {
    let _ = validate_cloud_renew_inputs(agent_id, lease_seconds)?;
    Err(error::DecapodError::NotImplemented(
        "CLOUD_CAPABILITY_DISABLED: hosted lease renewal requires supabase-cloud".into(),
    ))
}

#[cfg(feature = "supabase-cloud")]
fn cloud_release_custody_if_bound(
    root: &Path,
    id: &str,
    actor: &str,
    reason: &str,
    yield_lease: bool,
) -> Result<(), error::DecapodError> {
    use crate::core::cloud_workspace::{CloudCustodyStore, custody_release_or_reconcile};
    let (project_root, main_repo, toplevel) = resolve_cloud_repo_roots(root);
    let Ok(identity) = crate::core::repo_identity::resolve_repository_identity(&project_root)
    else {
        return Ok(());
    };
    let custody_store = CloudCustodyStore::machine()?;
    let bound = custody_store.find_custody_for_task(
        &main_repo,
        Some(&toplevel),
        &identity.canonical_name,
        id,
        None,
    )?;
    let meta = custody_store.load_lease_metadata(&identity.canonical_name, id)?;
    let has_fence = bound
        .as_ref()
        .is_some_and(|r| r.fencing_generation.is_some())
        || meta
            .as_ref()
            .is_some_and(|m| m.fencing_generation.is_some());
    if !has_fence {
        let _ = custody_store.remove_lease_metadata(&identity.canonical_name, id);
        return Ok(());
    }
    let config_root =
        crate::core::cloud_workspace::resolve_cloud_config_root(&main_repo, &toplevel);
    let (transport, routed) = crate::core::cloud_proof::DactylProofControlTransport::from_context(
        config_root,
        &identity,
    )?;
    custody_release_or_reconcile(
        &transport,
        &custody_store,
        &main_repo,
        &routed.canonical_name,
        id,
        actor,
        reason,
        yield_lease,
        bound.as_ref(),
    )?;
    Ok(())
}

#[cfg(not(feature = "supabase-cloud"))]
fn cloud_release_custody_if_bound(
    _root: &Path,
    _id: &str,
    _actor: &str,
    _reason: &str,
    _yield_lease: bool,
) -> Result<(), error::DecapodError> {
    Ok(())
}

#[cfg(feature = "supabase-cloud")]
fn cloud_handoff_task(
    root: &Path,
    id: &str,
    to: &str,
    from: Option<&str>,
    summary: &str,
    lease_seconds: Option<u64>,
    acting_agent: &str,
) -> Result<JsonValue, error::DecapodError> {
    use crate::core::cloud_workspace::{CloudCustodyStore, custody_handoff_or_reconcile};
    if authoring::is_missing_or_unknown_actor(acting_agent) {
        return Err(authoring::authoring_actor_required_error());
    }
    if to.trim().is_empty() {
        return Err(error::DecapodError::ValidationError(
            "HANDOFF_INVALID_TARGET: handoff requires a non-empty --to agent id".into(),
        ));
    }
    if from.is_some_and(|agent| agent == to) {
        return Err(error::DecapodError::ValidationError(format!(
            "HANDOFF_SAME_AGENT: handoff from and to must differ; both are '{to}'"
        )));
    }
    let ttl = lease_seconds.unwrap_or(DEFAULT_CLAIM_LEASE_SECS);
    if !(60..=86400).contains(&ttl) {
        return Err(error::DecapodError::ValidationError(format!(
            "CLOUD_LEASE_TTL_INVALID: lease_seconds must be in 60..=86400, got {ttl}"
        )));
    }
    let (project_root, main_repo, toplevel) = resolve_cloud_repo_roots(root);
    let identity = crate::core::repo_identity::resolve_repository_identity(&project_root)?;
    let config_root =
        crate::core::cloud_workspace::resolve_cloud_config_root(&main_repo, &toplevel);
    let (transport, routed) = crate::core::cloud_proof::DactylProofControlTransport::from_context(
        config_root,
        &identity,
    )?;
    let custody_store = CloudCustodyStore::machine()?;
    let bound = custody_store.find_custody_for_task(
        &main_repo,
        Some(&toplevel),
        &routed.canonical_name,
        id,
        None,
    )?;
    let receipt = custody_handoff_or_reconcile(
        &transport,
        &custody_store,
        &main_repo,
        &routed.canonical_name,
        id,
        acting_agent,
        to,
        from,
        ttl as i64,
        summary,
        bound.as_ref(),
    )?;
    Ok(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.handoff",
        "status": "ok",
        "root": root.to_string_lossy(),
        "backend": "dactyl",
        "id": id,
        "from": from.unwrap_or(acting_agent),
        "to": to,
        "task_revision": receipt.task_revision,
        "fencing_generation": receipt.fencing_generation,
        "lease_expires_at": receipt.expires_at,
        "result": {
            "status": "ok",
            "assigned_to": receipt.assigned_to,
            "task_revision": receipt.task_revision,
            "lease_generation": receipt.fencing_generation,
            "lease_expires_at": receipt.expires_at,
        }
    }))
}

#[cfg(not(feature = "supabase-cloud"))]
fn cloud_handoff_task(
    _root: &Path,
    _id: &str,
    _to: &str,
    _from: Option<&str>,
    _summary: &str,
    _lease_seconds: Option<u64>,
    _acting_agent: &str,
) -> Result<JsonValue, error::DecapodError> {
    Err(error::DecapodError::NotImplemented(
        "HANDOFF_PROFILE_UNSUPPORTED: hosted lease handoff requires supabase-cloud".into(),
    ))
}

pub fn run_cloud_todo_command_with_store(
    root: &Path,
    command: &TodoCommand,
    store: &dyn TodoStore,
) -> Result<JsonValue, error::DecapodError> {
    check_cloud_todo_preflight(root, command)?;
    if let Some(result) = dispatch_cloud_renew(root, command) {
        return result;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error::DecapodError::ValidationError(error.to_string()))?;
    runtime.block_on(run_cloud_todo_command_with_store_async(
        root,
        command,
        store,
        crate::core::repo_identity::DOGFOOD_REPOSITORY,
        None,
    ))
}

async fn cloud_get_task(
    root: &Path,
    store: &dyn TodoStore,
    id: &str,
    repo_slug: Option<&str>,
) -> Result<JsonValue, error::DecapodError> {
    let item = store
        .get_task(id)
        .await
        .map_err(|error| cloud_error(error, repo_slug))?;
    Ok(serde_json::json!({
        "ts": now_iso(),
        "cmd": "todo.get",
        "status": if item.is_some() { "ok" } else { "not_found" },
        "root": root.to_string_lossy(),
        "backend": "dactyl",
        "item": item,
    }))
}

pub fn run_todo_cli(store: &Store, cli: TodoCli) -> Result<(), error::DecapodError> {
    let project_root = project_root_from_store_root(&store.root)?;
    run_todo_cli_in_workspace(store, &project_root, cli)
}

pub fn run_todo_cli_in_workspace(
    store: &Store,
    workspace_root: &Path,
    mut cli: TodoCli,
) -> Result<(), error::DecapodError> {
    // Route `[repo] backend = "darkmatter"` / `"cloud"` in-place through the unified Memoria Cloud
    // backend (`SidecarStateRepo::open_cloud_memoria` via `memoria-core`) with zero Git-style storage gates
    // and zero local SQLite fallback! Honor invoking-workspace backend declaration in
    // mixed worktrees (local worktree under a darkmatter root stays local).
    let invoking_backend = if workspace_root.join(".decapod/config.toml").is_file() {
        crate::cli::DecapodProjectConfig::load(workspace_root)
            .map(|cfg| cfg.repo.effective_backend())
            .unwrap_or_else(|_| {
                crate::core::state_runtime::effective_backend_for_project(workspace_root)
            })
    } else {
        crate::core::state_runtime::effective_backend_for_project(workspace_root)
    };
    if invoking_backend.is_cloud() && !matches!(cli.command, TodoCommand::Operations) {
        if matches!(
            cli.command,
            TodoCommand::Transfer { .. }
                | TodoCommand::Journal {
                    command: TodoJournalCommand::Verify
                }
        ) {
            return Err(error::DecapodError::ValidationError(
                "DARKMATTER_SQLITE_COMMAND_UNSUPPORTED: `todo journal` and `todo transfer` operate only on local SQLite; `[repo] backend = \"darkmatter\"` stores canonical tasks natively in Supabase/Propodus Memoria".into(),
            ));
        }
        if cli.operation_id.is_some() && !matches!(cli.command, TodoCommand::Add { .. }) {
            return Err(error::DecapodError::ValidationError(
                "--operation-id is only supported for cloud todo add".into(),
            ));
        }
        if (cli.external_intent_uri.is_some() || cli.sync_policy.is_some())
            && !matches!(cli.command, TodoCommand::Add { .. })
        {
            return Err(error::DecapodError::ValidationError(
                "INTENT_INTAKE_FLAG_ONLY_FOR_ADD: --external-intent-uri and --sync-policy are only supported on `todo add`".into(),
            ));
        }
        if cli.sync_policy.is_some() && cli.external_intent_uri.is_none() {
            return Err(error::DecapodError::ValidationError(
                "INTENT_INTAKE_SYNC_POLICY_REQUIRES_URI: --sync-policy requires --external-intent-uri".into(),
            ));
        }
        check_cloud_todo_preflight(workspace_root, &cli.command)?;
        let admitted_intake = if let Some(raw_uri) = cli.external_intent_uri.as_deref() {
            let sync_policy = match cli.sync_policy.as_deref() {
                Some(raw) => crate::core::intent_intake::SyncPolicy::parse(raw)?,
                None => crate::core::intent_intake::SyncPolicy::IntakeOnly,
            };
            let TodoCommand::Add {
                title,
                description,
                owner,
                r#ref,
                ..
            } = &mut cli.command
            else {
                unreachable!("validated above");
            };
            let prompt_text =
                crate::core::intent_intake::combine_task_prompt_text(title, description);
            let principal = if !owner.trim().is_empty() {
                owner.trim().to_string()
            } else {
                let current = crate::current_agent_id();
                if current.trim().is_empty() || current == "unknown" {
                    "human_operator".to_string()
                } else {
                    current
                }
            };
            let intake = crate::core::intent_intake::admit_intent_intake(
                &crate::core::intent_intake::IntentIntakeRequest {
                    external_intent_uri: raw_uri.to_string(),
                    prompt_text,
                    submitted_by_principal: principal,
                    sync_policy,
                },
            )?;
            if !r#ref.trim().is_empty() && r#ref.trim() != intake.external_intent_uri {
                return Err(error::DecapodError::ValidationError(format!(
                    "INTENT_INTAKE_REF_CONFLICT: --ref '{}' conflicts with --external-intent-uri '{}'",
                    r#ref.trim(),
                    intake.external_intent_uri
                )));
            }
            *r#ref = intake.external_intent_uri.clone();
            Some(intake)
        } else {
            None
        };

        let emit_cloud_error = |error: &error::DecapodError| {
            let structured = matches!(cli.format, OutputFormat::Json)
                || !std::io::stdin().is_terminal()
                || crate::core::headless::is_headless()
                || std::env::var_os("GITHUB_ACTIONS").is_some();
            if structured {
                match error {
                    error::DecapodError::CloudTodo(diagnostic) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(diagnostic)
                                .expect("diagnostic serializes")
                        );
                    }
                    error::DecapodError::CloudAuth(diagnostic) => {
                        println!("{}", serde_json::to_string_pretty(diagnostic).unwrap());
                    }
                    error::DecapodError::CloudResourceContention(diagnostic) => {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(diagnostic)
                                .expect("diagnostic serializes")
                        );
                    }
                    _ => {}
                }
            }
        };

        let journal = matches!(cli.command, TodoCommand::Add { .. })
            .then(CloudTodoJournal::machine)
            .transpose()?;
        let identity = crate::core::memoria_cloud::resolve_darkmatter_identity(workspace_root)?;
        let logical_api_url = CloudRuntimeConfig::logical_cloud()
            .map(|cfg| cfg.api_url)
            .unwrap_or_default();
        let mut operation = cloud_add_request(&cli.command)
            .map(|payload| {
                OperationRecord::new(
                    cloud_todo_operation::fingerprint(
                        &logical_api_url,
                        &identity.canonical_name,
                        &payload,
                    ),
                    cli.operation_id.as_deref(),
                )
            })
            .transpose()?;
        if let (Some(op), Some(j)) = (&mut operation, journal.as_ref()) {
            *op = j.prepare(op)?;
        }

        let sidecar =
            match crate::core::state_runtime::open_memoria_state_for_project(workspace_root) {
                Ok(repo) => repo,
                Err(error) => {
                    if let (Some(op), Some(j)) = (&operation, journal.as_ref()) {
                        let kind = cloud_todo_operation::failure_kind(&error);
                        let _ = j.finish(op, Outcome::BlockedBeforeSubmit, Some(kind));
                        let diagnostic = if let error::DecapodError::CloudAuth(auth) = &error {
                            cloud_todo_diagnostic_with_auth(
                                op,
                                Outcome::BlockedBeforeSubmit,
                                kind,
                                auth,
                            )
                        } else {
                            CloudTodoDiagnostic::new(op, Outcome::BlockedBeforeSubmit, kind)
                        };
                        let wrapped = error::DecapodError::CloudTodo(diagnostic);
                        emit_cloud_error(&wrapped);
                        return Err(wrapped);
                    }
                    emit_cloud_error(&error);
                    return Err(error);
                }
            };

        if let (Some(op), Some(j)) = (&mut operation, journal.as_ref()) {
            let routed_repo = sidecar
                .cloud_driver()
                .map(|d| d.project_id().to_string())
                .unwrap_or_else(|| identity.canonical_name.clone());
            *op = j.bind_route(
                op,
                &cloud_todo_operation::fingerprint(
                    &logical_api_url,
                    &routed_repo,
                    &serde_json::json!({"kind":"resolved-project-v1"}),
                ),
                &cloud_todo_operation::fingerprint(
                    &logical_api_url,
                    &identity.canonical_name,
                    &serde_json::json!({"kind":"resolved-project-v1"}),
                ),
            )?;
            let _ = j.finish(op, Outcome::OutcomeUnknown, None);
            if op.status != Outcome::Succeeded {
                op.status = Outcome::OutcomeUnknown;
            }
        }

        let mut out =
            match todo_state::run_state_todo_command(store, workspace_root, &sidecar, &cli.command)
            {
                Ok(out) => {
                    if let (Some(op), Some(j)) = (&operation, journal.as_ref()) {
                        let _ = j.finish(op, Outcome::Succeeded, None);
                    }
                    out
                }
                Err(error) => {
                    if let (Some(op), Some(j)) = (&operation, journal.as_ref()) {
                        let kind = cloud_todo_operation::failure_kind(&error);
                        let outcome = if matches!(
                            kind,
                            cloud_todo_operation::FailureKind::Authentication
                                | cloud_todo_operation::FailureKind::Authorization
                        ) {
                            Outcome::BlockedBeforeSubmit
                        } else {
                            Outcome::OutcomeUnknown
                        };
                        let _ = j.finish(op, outcome, Some(kind));
                        let diagnostic = if let error::DecapodError::CloudAuth(auth) = &error {
                            cloud_todo_diagnostic_with_auth(op, outcome, kind, auth)
                        } else {
                            CloudTodoDiagnostic::new(op, outcome, kind)
                        };
                        let wrapped = error::DecapodError::CloudTodo(diagnostic);
                        emit_cloud_error(&wrapped);
                        return Err(wrapped);
                    }
                    emit_cloud_error(&error);
                    return Err(error);
                }
            };
        if matches!(cli.command, TodoCommand::Add { .. }) {
            attach_intent_intake_metadata(&mut out, admitted_intake);
        }
        enrich_todo_output_external_intent_uri(&mut out);
        match cli.format {
            OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&out).unwrap()),
            OutputFormat::Text => match &cli.command {
                TodoCommand::List { .. } => {
                    let items = out
                        .get("items")
                        .and_then(JsonValue::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if items.is_empty() {
                        println!("No tasks found.");
                    } else {
                        println!(
                            "Tasks (darkmatter/memoria: {}):",
                            sidecar.repo_root().display()
                        );
                        for v in &items {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("?");
                            let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("?");
                            let prio = v.get("priority").and_then(|x| x.as_str()).unwrap_or("?");
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                            let scope = v.get("scope").and_then(|x| x.as_str()).unwrap_or("root");
                            println!("- {id} [{status}|{prio}|{scope}] {title}");
                        }
                    }
                }
                TodoCommand::Claim { .. } => {
                    if let Some(summary) = format_claim_conflict_stderr(&out) {
                        eprintln!("{summary}");
                    }
                    println!("{}", serde_json::to_string(&out).unwrap());
                }
                _ => println!("{}", serde_json::to_string(&out).unwrap()),
            },
        }
        return Ok(());
    }

    run_todo_cli_with_cloud_factory_in_workspace(
        store,
        workspace_root,
        cli,
        &DactylCloudTodoStoreFactory {
            project_root: workspace_root.to_path_buf(),
            authenticated_context: std::cell::RefCell::new(None),
        },
    )
}

pub fn run_todo_cli_with_cloud_factory<F: CloudTodoStoreFactory>(
    store: &Store,
    cli: TodoCli,
    factory: &F,
) -> Result<(), error::DecapodError> {
    let workspace_root = project_root_from_store_root(&store.root)?;
    run_todo_cli_with_cloud_factory_in_workspace(store, &workspace_root, cli, factory)
}

fn attach_intent_intake_metadata(
    out: &mut JsonValue,
    admitted: Option<crate::core::intent_intake::IntentIntakeRecord>,
) {
    let Some(mut intake) = admitted else {
        return;
    };
    if let Some(id) = out.get("id").and_then(JsonValue::as_str) {
        intake.bound_task_id = Some(id.to_string());
        intake.bound_intent_anchor = Some(format!("intent:todo:{id}"));
    }
    if let Some(obj) = out.as_object_mut() {
        obj.insert(
            "external_intent_uri".to_string(),
            JsonValue::String(intake.external_intent_uri.clone()),
        );
        if let Ok(val) = serde_json::to_value(&intake) {
            obj.insert("intent_intake".to_string(), val);
        }
    }
}

fn enrich_task_object_external_intent_uri(item: &mut JsonValue) {
    let Some(obj) = item.as_object_mut() else {
        return;
    };
    if obj.contains_key("external_intent_uri") {
        return;
    }
    let Some(raw_ref) = obj.get("ref").and_then(JsonValue::as_str) else {
        return;
    };
    if let Some(parsed) = crate::core::intent_intake::try_extract_external_intent_uri(raw_ref) {
        obj.insert(
            "external_intent_uri".to_string(),
            JsonValue::String(parsed.canonical_uri),
        );
    }
}

fn enrich_todo_output_external_intent_uri(out: &mut JsonValue) {
    let Some(obj) = out.as_object_mut() else {
        return;
    };
    if let Some(item) = obj.get_mut("item") {
        enrich_task_object_external_intent_uri(item);
    }
    if let Some(items) = obj.get_mut("items").and_then(JsonValue::as_array_mut) {
        for item in items {
            enrich_task_object_external_intent_uri(item);
        }
    }
}

pub fn run_todo_cli_with_cloud_factory_in_workspace<F: CloudTodoStoreFactory>(
    store: &Store,
    workspace_root: &Path,
    mut cli: TodoCli,
    factory: &F,
) -> Result<(), error::DecapodError> {
    let root = &store.root;
    if matches!(
        cli.command,
        TodoCommand::Transfer { .. }
            | TodoCommand::Journal {
                command: TodoJournalCommand::Verify
            }
    ) && crate::core::state_runtime::is_state_project(workspace_root)
    {
        return Err(error::DecapodError::ValidationError(
            "STATE_SQLITE_COMMAND_UNSUPPORTED: `todo rebuild`, `todo journal`, and `todo transfer` operate only on legacy SQLite (`[repo] backend = \"sqlite\"`); `[repo] backend = \"local\"` stores canonical tasks in the Git-native `<repo>.decapod` Memoria sidecar (inspect with `decapod state status`)".into(),
        ));
    }
    if let TodoCommand::Transfer { command } = &cli.command {
        let out = task_journal::transfer::run(root, command, &mutation_actor(None))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&out)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        );
        return Ok(());
    }
    if matches!(
        cli.command,
        TodoCommand::Journal {
            command: TodoJournalCommand::Verify
        }
    ) {
        let out = task_journal_verify(root)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&out)
                .map_err(|e| error::DecapodError::ValidationError(e.to_string()))?
        );
        if out["status"] != "ok" {
            return Err(error::DecapodError::ValidationError("TASK_JOURNAL_CONFLICT: inspect the emitted projection differences; verification did not pass".into()));
        }
        return Ok(());
    }
    if matches!(cli.command, TodoCommand::Operations) {
        let records = CloudTodoJournal::machine()?.list()?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "schema_version": "decapod.cloud.todo-operations.v1", "operations": records
            }))
            .expect("operation records serialize")
        );
        return Ok(());
    }
    if cli.operation_id.is_some() && !matches!(cli.command, TodoCommand::Add { .. }) {
        return Err(error::DecapodError::ValidationError(
            "--operation-id is only supported for cloud todo add".into(),
        ));
    }
    if (cli.external_intent_uri.is_some() || cli.sync_policy.is_some())
        && !matches!(cli.command, TodoCommand::Add { .. })
    {
        return Err(error::DecapodError::ValidationError(
            "INTENT_INTAKE_FLAG_ONLY_FOR_ADD: --external-intent-uri and --sync-policy are only supported on `todo add`".into(),
        ));
    }
    if cli.sync_policy.is_some() && cli.external_intent_uri.is_none() {
        return Err(error::DecapodError::ValidationError(
            "INTENT_INTAKE_SYNC_POLICY_REQUIRES_URI: --sync-policy requires --external-intent-uri"
                .into(),
        ));
    }
    let admitted_intake = if let Some(raw_uri) = cli.external_intent_uri.as_deref() {
        let sync_policy = match cli.sync_policy.as_deref() {
            Some(raw) => crate::core::intent_intake::SyncPolicy::parse(raw)?,
            None => crate::core::intent_intake::SyncPolicy::IntakeOnly,
        };
        let TodoCommand::Add {
            title,
            description,
            owner,
            r#ref,
            ..
        } = &mut cli.command
        else {
            unreachable!("validated above");
        };
        let prompt_text = crate::core::intent_intake::combine_task_prompt_text(title, description);
        let principal = if !owner.trim().is_empty() {
            owner.trim().to_string()
        } else {
            let current = crate::current_agent_id();
            if current.trim().is_empty() || current == "unknown" {
                "human_operator".to_string()
            } else {
                current
            }
        };
        let intake = crate::core::intent_intake::admit_intent_intake(
            &crate::core::intent_intake::IntentIntakeRequest {
                external_intent_uri: raw_uri.to_string(),
                prompt_text,
                submitted_by_principal: principal,
                sync_policy,
            },
        )?;
        if !r#ref.trim().is_empty() && r#ref.trim() != intake.external_intent_uri {
            return Err(error::DecapodError::ValidationError(format!(
                "INTENT_INTAKE_REF_CONFLICT: --ref '{}' conflicts with --external-intent-uri '{}'",
                r#ref.trim(),
                intake.external_intent_uri
            )));
        }
        *r#ref = intake.external_intent_uri.clone();
        Some(intake)
    } else {
        None
    };
    if let Some((cloud, identity)) = cloud_runtime_for_project(workspace_root)? {
        let journal = matches!(cli.command, TodoCommand::Add { .. })
            .then(CloudTodoJournal::machine)
            .transpose()?;
        let mut out = match run_cloud_todo_command_with_factory(
            workspace_root,
            &cli.command,
            &cloud,
            &identity,
            factory,
            cli.operation_id.as_deref(),
            journal.as_ref(),
        ) {
            Ok(out) => out,
            Err(error @ error::DecapodError::CloudTodo(_)) => {
                if let error::DecapodError::CloudTodo(diagnostic) = &error
                    && (matches!(cli.format, OutputFormat::Json) || !std::io::stdin().is_terminal())
                {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(diagnostic).expect("diagnostic serializes")
                    );
                }
                return Err(error);
            }
            Err(error @ error::DecapodError::CloudAuth(_)) => {
                if (matches!(cli.format, OutputFormat::Json)
                    || !std::io::stdin().is_terminal()
                    || crate::core::headless::is_headless()
                    || std::env::var_os("GITHUB_ACTIONS").is_some())
                    && let error::DecapodError::CloudAuth(diagnostic) = &error
                {
                    println!("{}", serde_json::to_string_pretty(diagnostic).unwrap());
                }
                return Err(error);
            }
            Err(error @ error::DecapodError::CloudResourceContention(_)) => {
                if (matches!(cli.format, OutputFormat::Json)
                    || !std::io::stdin().is_terminal()
                    || crate::core::headless::is_headless()
                    || std::env::var_os("GITHUB_ACTIONS").is_some())
                    && let error::DecapodError::CloudResourceContention(diagnostic) = &error
                {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(diagnostic).expect("diagnostic serializes")
                    );
                }
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        attach_intent_intake_metadata(&mut out, admitted_intake.clone());
        enrich_todo_output_external_intent_uri(&mut out);
        match cli.format {
            OutputFormat::Json => println!("{}", serde_json::to_string_pretty(&out).unwrap()),
            OutputFormat::Text => {
                if matches!(cli.command, TodoCommand::List { .. }) {
                    let items = out
                        .get("items")
                        .and_then(JsonValue::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if items.is_empty() {
                        println!("No tasks found.");
                    } else {
                        println!("Cloud tasks (root: {}):", workspace_root.display());
                        for item in items {
                            println!(
                                "- {} [{}|{}|{}] {}",
                                item.get("id").and_then(JsonValue::as_str).unwrap_or("?"),
                                item.get("status")
                                    .and_then(JsonValue::as_str)
                                    .unwrap_or("?"),
                                item.get("priority")
                                    .and_then(JsonValue::as_str)
                                    .unwrap_or("?"),
                                item.get("scope")
                                    .and_then(JsonValue::as_str)
                                    .unwrap_or("repo"),
                                item.get("title").and_then(JsonValue::as_str).unwrap_or("")
                            );
                        }
                    }
                } else {
                    println!("{}", serde_json::to_string(&out).unwrap());
                }
            }
        }
        return Ok(());
    }
    if cli.operation_id.is_some() {
        return Err(error::DecapodError::ValidationError(
            "--operation-id requires the cloud backend; no local todo state was changed".into(),
        ));
    }
    if let Some(sidecar) = todo_state::state_runtime_for_project(workspace_root)? {
        let mut out =
            todo_state::run_state_todo_command(store, workspace_root, &sidecar, &cli.command)?;
        if matches!(cli.command, TodoCommand::Add { .. }) {
            attach_intent_intake_metadata(&mut out, admitted_intake.clone());
        }
        enrich_todo_output_external_intent_uri(&mut out);
        match cli.format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            }
            OutputFormat::Text => match &cli.command {
                TodoCommand::List { .. } => {
                    let items = out
                        .get("items")
                        .and_then(JsonValue::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if items.is_empty() {
                        println!("No tasks found.");
                    } else {
                        println!("Tasks (state: {}):", sidecar.repo_root().display());
                        for v in &items {
                            let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("?");
                            let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("?");
                            let prio = v.get("priority").and_then(|x| x.as_str()).unwrap_or("?");
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                            let scope = v.get("scope").and_then(|x| x.as_str()).unwrap_or("root");
                            println!("- {id} [{status}|{prio}|{scope}] {title}");
                        }
                    }
                }
                TodoCommand::Claim { .. } => {
                    if let Some(summary) = format_claim_conflict_stderr(&out) {
                        eprintln!("{summary}");
                    }
                    println!("{}", serde_json::to_string(&out).unwrap());
                }
                _ => {
                    println!("{}", serde_json::to_string(&out).unwrap());
                }
            },
        }
        return Ok(());
    }
    let mut out = match &cli.command {
        TodoCommand::Operations => unreachable!("handled without a task store"),
        TodoCommand::Add { .. } => {
            let mut added = add_task_local(root, &cli.command)?;
            attach_intent_intake_metadata(&mut added, admitted_intake);
            added
        }
        TodoCommand::List {
            status,
            scope,
            tags,
            title_search,
            dir,
        } => {
            let items = list_tasks_local(
                root,
                Some(status.clone()),
                scope.clone(),
                tags.clone(),
                title_search.clone(),
                dir.clone(),
            )?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.list",
                "status": "ok",
                "root": root.to_string_lossy(),
                "items": items,
            })
        }
        TodoCommand::Get { id } => {
            let t = get_task_local(root, id)?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.get",
                "status": if t.is_some() { "ok" } else { "not_found" },
                "root": root.to_string_lossy(),
                "item": t,
            })
        }
        TodoCommand::Show { id, id_positional } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo show")?;
            let t = get_task_local(root, &task_id)?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.get",
                "status": if t.is_some() { "ok" } else { "not_found" },
                "root": root.to_string_lossy(),
                "item": t,
            })
        }
        TodoCommand::Done {
            id,
            id_positional,
            validated,
            artifact,
            commit,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo done")?;
            if let Some(exp) = *expected_revision
                && exp < 0
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "expected_revision must be >= 0, got {exp}"
                )));
            }
            let project_root = workspace_root.to_path_buf();
            if commit.is_none() {
                crate::core::effective_grant::enforce_task_operation_if_delegated(
                    &project_root,
                    &store.root,
                    "todo.done",
                    &crate::current_agent_id(),
                    &task_id,
                    None,
                    &[],
                )
                .map_err(|error| map_todo_done_grant_denial(&task_id, error))?;
                if crate::plan_governance::load_plan(&project_root)?.is_some() {
                    crate::plan_governance::ensure_execute_ready(
                        crate::plan_governance::ExecuteCheckInput {
                            project_root: &project_root,
                            store_root: &store.root,
                            todo_id: Some(&task_id),
                        },
                    )?;
                }
            }
            // Preparation executes actual verification while the task remains open.
            // The final transition rechecks dependencies and task revision under lock.
            if commit.is_some() && (!*validated || !artifact.is_empty()) {
                return Err(error::DecapodError::ValidationError(
                    "Historical completion requires --validated and cannot capture replacement --artifact inputs".into(),
                ));
            }
            let prepared = if crate::core::group_broker::is_internal_invocation()
                && *validated
                && let Ok(request_id) = std::env::var("DECAPOD_GROUP_BROKER_REQUEST_ID")
                && let Some(handoff) = verify::consume_prepared_done_handoff(
                    store,
                    &project_root,
                    &task_id,
                    commit.as_deref(),
                    &request_id,
                )? {
                Some(handoff)
            } else if let Some(sha) = commit {
                Some(verify::prepare_historical_completion(
                    store,
                    &project_root,
                    &task_id,
                    sha,
                )?)
            } else if *validated {
                Some(verify::prepare_verified_completion(
                    store,
                    &project_root,
                    &task_id,
                    artifact.clone(),
                )?)
            } else {
                None
            };
            let current = get_task_local(root, &task_id)?.ok_or_else(|| {
                error::DecapodError::ValidationError(format!("Task {task_id} not found"))
            })?;
            let mut out = if commit.is_some() && current.status == "done" {
                if let Some(exp) = *expected_revision
                    && current.revision != exp
                {
                    return Err(error::DecapodError::revision_conflict(
                        &task_id,
                        exp,
                        current.revision,
                        "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
                    ));
                }
                let proof = prepared.as_ref().ok_or_else(|| {
                    error::DecapodError::ValidationError(
                        "Historical completion proof is missing".into(),
                    )
                })?;
                verify::complete_historical_done_task(store, proof)?;
                serde_json::json!({
                    "ts": now_iso(), "cmd": "todo.done", "status": "ok", "id": task_id,
                    "revision": current.revision,
                    "completion": "historical_validation",
                    "publication_ready": false,
                    "candidate_sha": commit,
                    "result": {"status":"ok", "id":task_id, "revision":current.revision},
                })
            } else {
                let (revision, status) = prepared
                    .as_ref()
                    .map_or((current.revision, current.status.as_str()), |proof| {
                        (proof.expected_revision(), proof.expected_status())
                    });
                update_status_with_verification(
                    store,
                    &task_id,
                    revision,
                    status,
                    "done",
                    "task.done",
                    serde_json::json!({}),
                    prepared.as_ref(),
                    *expected_revision,
                )
                .map_err(|error| match error {
                    // The broker policy gate runs before entering the task transaction.
                    error::DecapodError::PolicyDenied(reason) => {
                        error::DecapodError::MutationRejectedBeforeWrite(reason)
                    }
                    other => other,
                })?
            };
            if commit.is_some() && out.get("status").and_then(|v| v.as_str()) == Some("ok") {
                out["completion"] = "historical_validation".into();
                out["publication_ready"] = false.into();
                out["candidate_sha"] = serde_json::json!(commit);
            }
            if !*validated && out.get("status").and_then(|v| v.as_str()) == Some("ok") {
                mark_todo_claimed_pending_proof(store, &task_id)?;
                let remediation = if let Some(sha) =
                    crate::core::validation_history::latest_candidate_for_task(store, &task_id)
                {
                    format!(
                        "Task closed without --validated (status=CLAIMED); subsequent `decapod validate` runs will require proof. Recover with `decapod todo done {task_id} --validated --commit {sha}` (if integrated into the accepted branch), `decapod qa verify regen {task_id}`, or `decapod qa verify recover --artifact {task_id}=<file>`."
                    )
                } else {
                    format!(
                        "Task closed without --validated (status=CLAIMED); subsequent `decapod validate` runs will require proof. Recover with `decapod qa verify regen {task_id}` or `decapod qa verify recover --artifact {task_id}=<file>` (or `decapod todo done {task_id} --validated --commit <sha>` once validated)."
                    )
                };
                out["verification_status"] = serde_json::json!("CLAIMED");
                out["remediation"] = serde_json::json!(remediation);
            }
            if let Some(repo_root) = root.parent().and_then(|p| p.parent()) {
                let _ = crate::core::workspace_gc::reconcile_bounded(repo_root, "todo.done", false);
            }
            out
        }
        TodoCommand::Archive {
            id,
            id_positional,
            expected_revision,
        } => {
            let task_id = resolve_task_id_arg(id, id_positional, "todo archive")?;
            let current = get_task_local(root, &task_id)?.ok_or_else(|| {
                error::DecapodError::ValidationError(format!("Task {task_id} not found"))
            })?;
            let out = update_status_with_verification(
                store,
                &task_id,
                current.revision,
                &current.status,
                "archived",
                "task.archive",
                serde_json::json!({}),
                None,
                *expected_revision,
            )
            .map_err(|error| match error {
                // Archive has a single mutation; its broker policy gate runs
                // before the task transaction is entered.
                error::DecapodError::PolicyDenied(reason) => {
                    error::DecapodError::MutationRejectedBeforeWrite(reason)
                }
                other => other,
            })?;
            if let Some(repo_root) = root.parent().and_then(|p| p.parent()) {
                let _ =
                    crate::core::workspace_gc::reconcile_bounded(repo_root, "todo.archive", false);
            }
            out
        }
        TodoCommand::Comment {
            id,
            comment,
            expected_revision,
        } => comment_task_with_expected_revision(root, id, comment, *expected_revision)?,
        TodoCommand::Edit {
            id,
            title,
            description,
            owner,
            category,
            expected_revision,
        } => edit_task_with_expected_revision(
            root,
            id,
            title.as_deref(),
            description.as_deref(),
            owner.as_deref(),
            category.as_deref(),
            *expected_revision,
        )?,
        TodoCommand::Claim {
            id,
            agent,
            mode,
            lease_seconds,
            intent_anchor,
        } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            let agent_id = agent_id.as_str();
            let mut out = claim_task_with_lease_local(
                root,
                id,
                agent_id,
                *mode,
                *lease_seconds,
                intent_anchor.clone(),
            )?;
            let claim_ok = out
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("error")
                == "ok";
            let in_container = env_bool("DECAPOD_CONTAINER", false);
            let autorun_enabled = env_bool("DECAPOD_CLAIM_AUTORUN", true);

            if *mode == ClaimMode::Exclusive && claim_ok && !in_container && autorun_enabled {
                let launch = if crate::core::group_broker::is_internal_invocation() {
                    serde_json::json!({"status": "pending", "code": "claim_container_followup"})
                } else {
                    match get_task_local(root, id) {
                        Ok(Some(task)) => {
                            run_claim_container_followup(store, agent_id, id, &task.title, None)
                        }
                        Ok(None) => claim_container_warning(
                            "Claimed task is no longer available; inspect claim status.",
                        ),
                        Err(err) => claim_container_warning(&err.to_string()),
                    }
                };
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("container".to_string(), launch);
                }
            }

            if claim_ok && let Some(repo_root) = root.parent().and_then(|p| p.parent()) {
                let _ =
                    crate::core::workspace_gc::reconcile_bounded(repo_root, "todo.claim", false);
            }
            if claim_ok {
                attach_local_usable_horizon(&mut out, workspace_root, agent_id);
            }

            out
        }
        TodoCommand::ClaimStatus { id } => claim_status(root, id)?,
        TodoCommand::WorkClaim { id } => {
            let claim = get_work_claim_local(root, id)?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.work-claim",
                "status": if claim.is_some() { "ok" } else { "not_found" },
                "root": root.to_string_lossy(),
                "item": claim,
            })
        }
        TodoCommand::Renew {
            id,
            agent,
            lease_seconds,
            heartbeat,
        } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            let agent_id = agent_id.as_str();
            let mut out = if *heartbeat {
                heartbeat_claim_lease(root, id, agent_id, *lease_seconds, None)?
            } else {
                renew_claim_lease(root, id, agent_id, *lease_seconds)?
            };
            attach_local_usable_horizon(&mut out, workspace_root, agent_id);
            out
        }
        TodoCommand::Yield { id, agent, reason } => {
            let agent_id = resolve_and_verify_claim_actor(agent.as_deref())?;
            yield_claim_lease(root, id, &agent_id, reason)?
        }
        TodoCommand::Fleet { agent } => fleet_health(root, agent.as_deref())?,
        TodoCommand::Delegate {
            parent,
            child,
            recipient,
            allow,
            deny,
            ops,
            resource,
            budget_total,
            budget_child,
            depth,
        } => delegate_task_local(
            root,
            workspace_root,
            parent,
            child.as_deref(),
            recipient.as_deref(),
            allow,
            deny,
            ops,
            resource.as_deref(),
            *budget_total,
            *budget_child,
            *depth,
        )?,
        TodoCommand::Release { id } => release_task_local(root, id)?,
        TodoCommand::Rebuild => rebuild_from_events(root)?,
        TodoCommand::Journal { command } => match command {
            TodoJournalCommand::Checkpoint {
                accept_historical_gap,
                reason,
            } => {
                let gaps = match (accept_historical_gap.is_empty(), reason) {
                    (false, Some(reason)) if !reason.trim().is_empty() => accept_historical_gap
                        .iter()
                        .map(|id| (id.clone(), reason.clone()))
                        .collect(),
                    (false, _) => {
                        return Err(error::DecapodError::ValidationError(
                            "--reason is required with --accept-historical-gap".into(),
                        ));
                    }
                    (true, Some(_)) => {
                        return Err(error::DecapodError::ValidationError(
                            "--accept-historical-gap is required with --reason".into(),
                        ));
                    }
                    (true, None) => Vec::new(),
                };
                task_journal_checkpoint_many(root, gaps)?
            }
            TodoJournalCommand::Verify => task_journal_verify(root)?,
            TodoJournalCommand::Restore {
                expected_current_digest,
            } => task_journal_restore(root, expected_current_digest)?,
            TodoJournalCommand::ReconcileLegacy { .. } => {
                return Err(error::DecapodError::ValidationError(
                    "LEGACY_TODO_BOOTSTRAP_REQUIRED: use the native recovery dispatcher before storage initialization".into(),
                ));
            }
        },
        TodoCommand::Transfer { .. } => {
            unreachable!("transfer is dispatched before backend routing")
        }
        TodoCommand::Categories => {
            let categories = list_categories(root)?;
            serde_json::json!({ "categories": categories })
        }
        TodoCommand::RegisterAgent { agent, categories } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            register_agent_categories(root, agent_id, categories)?
        }
        TodoCommand::Ownerships { category, agent } => {
            let claims = list_category_ownerships(root, category.as_deref(), agent.as_deref())?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.ownerships",
                "status": "ok",
                "root": root.to_string_lossy(),
                "claims": claims,
            })
        }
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
            let heartbeat = record_heartbeat(root, agent_id)?;
            if !*autoclaim {
                heartbeat
            } else {
                let task_ids = list_claimable_tasks_for_agent(root, agent_id, *max_claims)?;
                let mut claimed: Vec<String> = Vec::new();
                let mut skipped: Vec<serde_json::Value> = Vec::new();

                for task_id in task_ids {
                    let claim_out = claim_task(root, &task_id, agent_id, ClaimMode::Exclusive)?;
                    let status = claim_out
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("error");
                    if status == "ok" {
                        claimed.push(task_id);
                    } else {
                        skipped.push(serde_json::json!({
                            "task_id": task_id,
                            "status": status,
                            "result": claim_out.get("result").cloned().unwrap_or(serde_json::json!({}))
                        }));
                    }
                }

                serde_json::json!({
                    "ts": now_iso(),
                    "cmd": "todo.heartbeat",
                    "status": "ok",
                    "root": root.to_string_lossy(),
                    "agent_id": agent_id,
                    "heartbeat": heartbeat,
                    "autoclaim": {
                        "enabled": true,
                        "max_claims": max_claims,
                        "claimed_task_ids": claimed,
                        "skipped": skipped
                    }
                })
            }
        }
        TodoCommand::Presence { agent } => {
            let agents = list_agent_presence(root, agent.as_deref())?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.presence",
                "status": "ok",
                "root": root.to_string_lossy(),
                "agents": agents,
            })
        }
        TodoCommand::WorkerRun {
            agent,
            task_id,
            max_tasks,
            lesson,
            autoclose,
        } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            if authoring::is_missing_or_unknown_actor(agent_id) {
                return Err(authoring::authoring_actor_required_error());
            }
            run_worker_loop(
                store,
                agent_id,
                task_id.as_deref(),
                *max_tasks,
                *lesson,
                *autoclose,
            )?
        }
        TodoCommand::Handoff {
            id,
            to,
            from,
            summary,
            lease_seconds,
        } => handoff_task(store, id, to, from.as_deref(), summary, *lease_seconds)?,
        TodoCommand::AddOwner {
            id,
            agent,
            claim_type,
        } => add_task_owner(root, id, agent, claim_type)?,
        TodoCommand::RemoveOwner { id, agent } => remove_task_owner(root, id, agent)?,
        TodoCommand::ListOwners { id } => {
            let owners = list_task_owners(root, id)?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.list_owners",
                "status": "ok",
                "root": root.to_string_lossy(),
                "task_id": id,
                "owners": owners,
            })
        }
        TodoCommand::RegisterExpertise {
            agent,
            category,
            level,
        } => {
            let default_agent =
                env::var("DECAPOD_AGENT_ID").unwrap_or_else(|_| "unknown".to_string());
            let agent_id = agent.as_deref().unwrap_or(&default_agent);
            register_agent_expertise(root, agent_id, category, level)?
        }
        TodoCommand::Expertise { agent, category } => {
            let expertise = list_agent_expertise(root, agent.as_deref(), category.as_deref())?;
            serde_json::json!({
                "ts": now_iso(),
                "cmd": "todo.expertise",
                "status": "ok",
                "root": root.to_string_lossy(),
                "expertise": expertise,
            })
        }
    };
    enrich_todo_output_external_intent_uri(&mut out);

    match cli.format {
        OutputFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
        OutputFormat::Text => match &cli.command {
            TodoCommand::List { .. } => {
                let items = out.get("items").cloned().unwrap_or(JsonValue::Null);
                if let Some(arr) = items.as_array() {
                    if arr.is_empty() {
                        println!("No tasks found.");
                        return Ok(());
                    }
                    println!("Tasks (root: {}):", root.display());
                    for v in arr {
                        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("?");
                        let status = v.get("status").and_then(|x| x.as_str()).unwrap_or("?");
                        let prio = v.get("priority").and_then(|x| x.as_str()).unwrap_or("?");
                        let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                        let scope = v.get("scope").and_then(|x| x.as_str()).unwrap_or("root");
                        println!("- {id} [{status}|{prio}|{scope}] {title}");
                    }
                } else {
                    println!("No tasks found.");
                }
            }
            TodoCommand::Categories => {
                if let Some(cats) = out.get("categories").and_then(|x| x.as_array()) {
                    if cats.is_empty() {
                        println!("No categories defined.");
                    } else {
                        println!("Available categories:");
                        for cat in cats {
                            let name = cat.get("name").and_then(|x| x.as_str()).unwrap_or("?");
                            let desc = cat
                                .get("description")
                                .and_then(|x| x.as_str())
                                .unwrap_or("");
                            let keywords =
                                cat.get("keywords").and_then(|x| x.as_str()).unwrap_or("");
                            println!("  {name} - {desc} (keywords: {keywords})");
                        }
                    }
                }
            }
            TodoCommand::Ownerships { .. } => {
                if let Some(claims) = out.get("claims").and_then(|x| x.as_array()) {
                    if claims.is_empty() {
                        println!("No category ownership claims.");
                    } else {
                        println!("Category ownership claims:");
                        for claim in claims {
                            let category = claim
                                .get("category")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let agent = claim
                                .get("agent_id")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let claimed_at = claim
                                .get("claimed_at")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            println!("  {category} -> {agent} (claimed_at: {claimed_at})");
                        }
                    }
                }
            }
            TodoCommand::Presence { .. } => {
                if let Some(agents) = out.get("agents").and_then(|x| x.as_array()) {
                    if agents.is_empty() {
                        println!("No agent presence records.");
                    } else {
                        println!("Agent presence:");
                        let now = now_unix_secs();
                        for agent in agents {
                            let id = agent
                                .get("agent_id")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let last_seen = agent
                                .get("last_seen")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let status =
                                agent.get("status").and_then(|x| x.as_str()).unwrap_or("?");
                            let age_secs = parse_epoch_z(last_seen)
                                .map(|v| now.saturating_sub(v).to_string())
                                .unwrap_or_else(|| "?".to_string());
                            println!(
                                "  {id} (status: {status}, last_seen: {last_seen}, age_s: {age_secs})"
                            );
                        }
                    }
                }
            }
            TodoCommand::ListOwners { .. } => {
                if let Some(owners) = out.get("owners").and_then(|x| x.as_array()) {
                    if owners.is_empty() {
                        println!("No additional owners for this task.");
                    } else {
                        println!("Task owners:");
                        for owner in owners {
                            let agent_id = owner
                                .get("agent_id")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let claim_type = owner
                                .get("claim_type")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            let claimed_at = owner
                                .get("claimed_at")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            println!("  {agent_id} [{claim_type}] (since: {claimed_at})");
                        }
                    }
                }
            }
            TodoCommand::Expertise { .. } => {
                if let Some(expertise) = out.get("expertise").and_then(|x| x.as_array()) {
                    if expertise.is_empty() {
                        println!("No expertise records found.");
                    } else {
                        println!("Agent expertise:");
                        for exp in expertise {
                            let agent = exp.get("agent_id").and_then(|x| x.as_str()).unwrap_or("?");
                            let category =
                                exp.get("category").and_then(|x| x.as_str()).unwrap_or("?");
                            let level = exp
                                .get("expertise_level")
                                .and_then(|x| x.as_str())
                                .unwrap_or("?");
                            println!("  {agent} -> {category} [{level}]");
                        }
                    }
                }
            }
            TodoCommand::Claim { .. } => {
                if let Some(summary) = format_claim_conflict_stderr(&out) {
                    eprintln!("{summary}");
                }
                println!("{}", serde_json::to_string(&out).unwrap());
            }
            _ => {
                // For non-list commands, text mode prints the minimal envelope.
                println!("{}", serde_json::to_string(&out).unwrap());
            }
        },
    }

    Ok(())
}

fn mark_todo_claimed_pending_proof(
    store: &Store,
    todo_id: &str,
) -> Result<(), error::DecapodError> {
    let ts = now_iso();
    let broker = DbBroker::new(&store.root);
    let db_path = todo_db_path(&store.root);
    with_task_journal(
        &broker,
        &db_path,
        "decapod",
        None,
        "todo.proof.claimed",
        TaskJournalSelection::Ids(vec![todo_id.to_owned()]),
        |conn| {
            ensure_schema(conn)?;
            conn.execute(
                "INSERT INTO task_verification(todo_id, proof_plan, verification_artifacts, last_verified_at, last_verified_status, last_verified_notes, verification_policy_days, updated_at)
                 VALUES(?1, ?2, NULL, ?3, ?4, ?5, 90, ?3)
                 ON CONFLICT(todo_id) DO UPDATE SET
                   proof_plan=excluded.proof_plan,
                   last_verified_at=excluded.last_verified_at,
                   last_verified_status=excluded.last_verified_status,
                   last_verified_notes=excluded.last_verified_notes,
                   updated_at=excluded.updated_at",
                crate::core::db::params![
                    todo_id,
                    "[\"validate_passes\"]",
                    ts,
                    "CLAIMED",
                    "Claimed complete; proof hooks not yet verified. Run `decapod todo done <id> --validated --commit <sha>`, `decapod qa verify regen <id>`, or `decapod qa verify recover --artifact <id>=<file>`.",
                ],
            )
            .map_err(error::DecapodError::StorageError)?;
            append_event(
                conn,
                &TodoEvent {
                    ts: ts.clone(),
                    event_id: crate::core::ulid::new_ulid(),
                    event_type: "task.proof.claimed".to_owned(),
                    status: "success".to_owned(),
                    task_id: Some(todo_id.to_owned()),
                    actor: mutation_actor(None),
                    payload: serde_json::json!({"last_verified_status":"CLAIMED","last_verified_notes":"Proof hooks pending verification"}),
                },
            )
        },
    )
}

/// Complete a task for an explicit actor and workspace root without reading
/// process-global environment variables or spawning `std::env::current_exe()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn complete_task_for_actor<F>(
    store: &Store,
    workspace_root: &Path,
    actor: &str,
    task_id: &str,
    validated: bool,
    commit: Option<&str>,
    artifact: &[String],
    expected_revision: Option<i64>,
    in_process_validator: Option<F>,
) -> Result<serde_json::Value, error::DecapodError>
where
    F: FnOnce() -> Result<(bool, String), error::DecapodError>,
{
    if let Some(exp) = expected_revision
        && exp < 0
    {
        return Err(error::DecapodError::ValidationError(format!(
            "expected_revision must be >= 0, got {exp}"
        )));
    }
    let root = &store.root;
    if let Some((cloud, identity)) = cloud_runtime(root)? {
        let project_root = project_root_from_store_root(root)?;
        let factory = inline_cloud_todo_factory(&project_root);
        let journal = CloudTodoJournal::machine()?;
        let cmd = TodoCommand::Done {
            id: Some(task_id.to_string()),
            id_positional: None,
            validated,
            commit: commit.map(str::to_string),
            artifact: artifact.to_vec(),
            expected_revision,
        };
        return run_cloud_todo_command_with_factory(
            &project_root,
            &cmd,
            &cloud,
            &identity,
            &factory,
            None,
            Some(&journal),
        );
    }
    if let Some(sidecar) = todo_state::state_runtime(root)? {
        return todo_state::complete_task_state(
            &sidecar,
            store,
            workspace_root,
            actor,
            task_id,
            validated,
            commit,
            artifact,
            expected_revision,
        );
    }

    let project_root = workspace_root.to_path_buf();
    if commit.is_none() {
        crate::core::effective_grant::enforce_task_operation_if_delegated(
            &project_root,
            root,
            "todo.done",
            actor,
            task_id,
            None,
            &[],
        )
        .map_err(|error| map_todo_done_grant_denial(task_id, error))?;
        if crate::plan_governance::load_plan(&project_root)?.is_some() {
            crate::plan_governance::ensure_execute_ready(
                crate::plan_governance::ExecuteCheckInput {
                    project_root: &project_root,
                    store_root: root,
                    todo_id: Some(task_id),
                },
            )?;
        }
    }
    if commit.is_some() && (!validated || !artifact.is_empty()) {
        return Err(error::DecapodError::ValidationError(
            "Historical completion requires --validated and cannot capture replacement --artifact inputs".into(),
        ));
    }
    let prepared = if let Some(sha) = commit {
        Some(verify::prepare_historical_completion(
            store,
            &project_root,
            task_id,
            sha,
        )?)
    } else if validated {
        if let Some(collector) = in_process_validator {
            Some(verify::prepare_verified_completion_with_collector(
                store,
                &project_root,
                task_id,
                artifact.to_vec(),
                collector,
            )?)
        } else {
            Some(verify::prepare_verified_completion(
                store,
                &project_root,
                task_id,
                artifact.to_vec(),
            )?)
        }
    } else {
        None
    };

    let current = get_task_local(root, task_id)?
        .ok_or_else(|| error::DecapodError::ValidationError(format!("Task {task_id} not found")))?;
    let mut out = if commit.is_some() && current.status == "done" {
        if let Some(exp) = expected_revision
            && current.revision != exp
        {
            return Err(error::DecapodError::revision_conflict(
                task_id,
                exp,
                current.revision,
                "re-read current task state with `decapod todo get --id <id>` and retry with the observed revision",
            ));
        }
        let proof = prepared.as_ref().ok_or_else(|| {
            error::DecapodError::ValidationError("Historical completion proof is missing".into())
        })?;
        verify::complete_historical_done_task(store, proof)?;
        serde_json::json!({
            "ts": now_iso(),
            "cmd": "todo.done",
            "status": "ok",
            "id": task_id,
            "revision": current.revision,
            "completion": "historical_validation",
            "publication_ready": false,
            "candidate_sha": commit,
            "result": {"status": "ok", "id": task_id, "revision": current.revision},
        })
    } else {
        let (revision, status) = prepared
            .as_ref()
            .map_or((current.revision, current.status.as_str()), |proof| {
                (proof.expected_revision(), proof.expected_status())
            });
        update_status_with_verification(
            store,
            task_id,
            revision,
            status,
            "done",
            "task.done",
            serde_json::json!({ "actor": actor }),
            prepared.as_ref(),
            expected_revision,
        )?
    };
    if commit.is_some() && out.get("status").and_then(|v| v.as_str()) == Some("ok") {
        out["completion"] = "historical_validation".into();
        out["publication_ready"] = false.into();
        out["candidate_sha"] = serde_json::json!(commit);
    }
    if !validated && out.get("status").and_then(|v| v.as_str()) == Some("ok") {
        mark_todo_claimed_pending_proof(store, task_id)?;
        let remediation = if let Some(sha) =
            crate::core::validation_history::latest_candidate_for_task(store, task_id)
        {
            format!(
                "Task closed without --validated (status=CLAIMED); subsequent `decapod validate` runs will require proof. Recover with `decapod todo done {task_id} --validated --commit {sha}` (if integrated into the accepted branch), `decapod qa verify regen {task_id}`, or `decapod qa verify recover --artifact {task_id}=<file>`."
            )
        } else {
            format!(
                "Task closed without --validated (status=CLAIMED); subsequent `decapod validate` runs will require proof. Recover with `decapod qa verify regen {task_id}` or `decapod qa verify recover --artifact {task_id}=<file>` (or `decapod todo done {task_id} --validated --commit <sha>` once validated)."
            )
        };
        out["verification_status"] = serde_json::json!("CLAIMED");
        out["remediation"] = serde_json::json!(remediation);
    }
    Ok(out)
}

/// Originating CLI admission inspects completion intent without exposing parser state.
pub(crate) fn is_validated_completion(cli: &TodoCli) -> bool {
    matches!(
        cli.command,
        TodoCommand::Done {
            validated: true,
            ..
        }
    )
}

/// Run slow historical/QA completion verification outside the exclusive
/// group-broker lock and persist a request-bound handoff for the short
/// transactional completion inside the brokered child.
pub(crate) fn prepare_validated_done_handoff(
    store: &Store,
    cli: &TodoCli,
    request_id: &str,
) -> Result<Option<PathBuf>, error::DecapodError> {
    let TodoCommand::Done {
        id,
        id_positional,
        validated: true,
        artifact,
        commit,
        ..
    } = &cli.command
    else {
        return Ok(None);
    };
    let task_id = resolve_task_id_arg(id, id_positional, "todo done")?;
    let project_root = crate::core::store::find_decapod_project_root(
        &std::env::current_dir().map_err(error::DecapodError::IoError)?,
    )
    .unwrap_or_else(|_| {
        store
            .root
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .unwrap_or(std::env::current_dir().unwrap())
    });
    if commit.is_none() && crate::plan_governance::load_plan(&project_root)?.is_some() {
        crate::plan_governance::ensure_execute_ready(crate::plan_governance::ExecuteCheckInput {
            project_root: &project_root,
            store_root: &store.root,
            todo_id: Some(&task_id),
        })?;
    }
    if commit.is_some() && !artifact.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "Historical completion requires --validated and cannot capture replacement --artifact inputs".into(),
        ));
    }
    let prepared = if let Some(sha) = commit {
        verify::prepare_historical_completion(store, &project_root, &task_id, sha)?
    } else {
        verify::prepare_verified_completion(store, &project_root, &task_id, artifact.clone())?
    };
    let path = verify::write_prepared_done_handoff(store, request_id, &prepared)?;
    Ok(Some(path))
}

fn attach_local_usable_horizon(out: &mut serde_json::Value, workspace_root: &Path, agent_id: &str) {
    let checkout = crate::core::workspace::observe_checkout(workspace_root);
    if !checkout.registered
        || !crate::core::workspace::is_admitted_isolated_workspace(workspace_root)
    {
        return;
    }
    let Some(lease_expires_at) = out
        .get("result")
        .and_then(|r| r.get("lease_expires_at"))
        .cloned()
    else {
        return;
    };
    if let Some(horizon) = crate::core::workspace_diagnostic::local_custody_horizon(
        workspace_root,
        agent_id,
        &lease_expires_at,
    ) && let Some(result_obj) = out.get_mut("result").and_then(|r| r.as_object_mut())
    {
        result_obj.insert("usable_horizon".to_string(), horizon);
    }
}

pub fn is_heartbeat_command(cli: &TodoCli) -> bool {
    matches!(cli.command, TodoCommand::Heartbeat { .. })
}

pub(crate) fn is_readonly_claim_command(cli: &TodoCli) -> bool {
    matches!(
        cli.command,
        TodoCommand::WorkClaim { .. } | TodoCommand::ClaimStatus { .. }
    )
}

pub(crate) fn is_mutating_command(cli: &TodoCli) -> bool {
    matches!(
        cli.command,
        TodoCommand::Add { .. }
            | TodoCommand::Done { .. }
            | TodoCommand::Archive { .. }
            | TodoCommand::Comment { .. }
            | TodoCommand::Edit { .. }
            | TodoCommand::Claim { .. }
            | TodoCommand::Renew { .. }
            | TodoCommand::Yield { .. }
            | TodoCommand::Delegate { .. }
            | TodoCommand::Release { .. }
            | TodoCommand::Rebuild
            | TodoCommand::RegisterAgent { .. }
            | TodoCommand::Heartbeat { .. }
            | TodoCommand::Handoff { .. }
            | TodoCommand::AddOwner { .. }
            | TodoCommand::RemoveOwner { .. }
            | TodoCommand::RegisterExpertise { .. }
    )
}
/// Machine-local operation inspection must not initialize or repair task state.
pub fn is_operation_inspection(cli: &TodoCli) -> bool {
    matches!(
        cli.command,
        TodoCommand::Operations
            | TodoCommand::Journal {
                command: TodoJournalCommand::Verify
            }
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/core/todo_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/core/cloud_todo_retry_tests.rs"]
mod cloud_retry_tests;

#[cfg(test)]
#[path = "../../../tests/unit/core/todo_release_tests.rs"]
mod release_tests;
