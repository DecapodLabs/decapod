//! Todo projection over Decapod's Dactyl storage boundary.
//!
//! This adapter deliberately speaks only SQL and Dactyl's normalized result
//! contract. Darkmatter authentication and repository scope are carried by the
//! versioned storage context; no todo request adds a backend, tenant, or
//! provider-specific query input.

use crate::core::backend::StorageContext;
use crate::core::cloud_todo_operation::{self, AdapterFailure, FailureKind, Outcome};
use crate::core::dactyl::{DactylBridge, OperationResult};
use crate::core::storage::{Task, TodoStore};
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use memoria_core::data_handler::{AtomicResult, Operation, Parameter, Rows};
use time::{OffsetDateTime, PlainDateTime};

pub(crate) const TASK_COLUMNS: &str = r#"repo_id, id, hash, title, description, status, assigned_to AS assignee, scope, dir_path, priority, category, tags, "ref", component, depends_on, blocks, intent_anchor, created_at, updated_at, version"#;

const PARITY_TASK_COLUMNS: &[&str] = &["ref", "component", "depends_on", "blocks", "intent_anchor"];

/// Dactyl-backed todo store used by the cloud command path.
pub use crate::core::cloud_proof::LeaseCustodyRecord;

pub struct DactylTodoStore {
    context: StorageContext,
    repository: String,
    leases: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, LeaseCustodyRecord>>>,
}

// Keep the physical SQL sink visible to conservative source analysis: a
// procedural derive can inject bindings that invalidate consumption evidence.
impl Clone for DactylTodoStore {
    fn clone(&self) -> Self {
        Self {
            context: self.context.clone(),
            repository: self.repository.clone(),
            leases: std::sync::Arc::clone(&self.leases),
        }
    }
}

/// Parse and validate shared `resource:<name>` tokens declared on a hosted task
/// scope before submitting any Cloud mutation batch (#2067).
///
/// Returns `Ok(vec![])` for tasks that do not declare any `resource:` tokens,
/// `Ok(resources)` for valid non-empty resource tokens, or a typed
/// `InvalidResourceScope` diagnostic (with arbitrary input redacted) when any
/// `resource:` token is empty, whitespace-only, or contains control characters.
pub fn parse_and_validate_resource_scopes(
    task_id: &str,
    scope: &str,
) -> std::result::Result<Vec<String>, Box<crate::core::error::CloudResourceContentionDiagnostic>> {
    let mut resources = Vec::new();
    for raw_token in scope.split([',', '|']) {
        let token = raw_token.trim();
        let lower = token.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("resource:") {
            let trimmed_name = rest.trim();
            if trimmed_name.is_empty()
                || trimmed_name
                    .chars()
                    .any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(Box::new(
                    crate::core::error::CloudResourceContentionDiagnostic::invalid_resource_scope(
                        task_id,
                        crate::core::error::CloudResourceContentionPhase::Preflight,
                    ),
                ));
            }
            resources.push(token.to_string());
        }
    }
    Ok(resources)
}

/// Classify a commit-time Cloud `todo claim` mutation error into a typed
/// shared-resource contention refusal when authoritative backend conflict or
/// invalid-resource-scope evidence applies (#2067).
///
/// Explicitly returns `None` for authentication, authorization, unavailable,
/// timeout, transport, rate-limit, quota, protocol, and corrupt errors so
/// unknown mutation outcomes and non-contention failures are never misclassified
/// as resource occupancy or silently retried.
pub fn classify_cloud_claim_mutation_error(
    task_id: &str,
    declared_resources: &[String],
    error: &memoria_core::data_handler::DactylError,
    post_conflict: Option<&crate::core::cloud_proof::ResourceConflict>,
) -> Option<crate::core::error::CloudResourceContentionDiagnostic> {
    use crate::core::error::{CloudResourceContentionDiagnostic, CloudResourceContentionPhase};
    use memoria_core::data_handler::AdapterErrorKind as K;

    let kind = error.adapter_kind()?;
    let code = error.adapter_code();

    if code == Some("invalid_resource_scope")
        && matches!(
            kind,
            K::InvalidOperation | K::Query | K::Value | K::Constraint
        )
    {
        return Some(CloudResourceContentionDiagnostic::invalid_resource_scope(
            task_id,
            CloudResourceContentionPhase::CommitRace,
        ));
    }

    if kind == K::Conflict && (code == Some("resource_occupied") || post_conflict.is_some()) {
        let resource = post_conflict
            .map(|c| c.resource.clone())
            .or_else(|| declared_resources.first().cloned());
        let blocking_task_id = post_conflict.map(|c| c.task_id.clone());
        let holder = post_conflict.map(|c| c.holder.clone());
        return Some(CloudResourceContentionDiagnostic::resource_occupied(
            task_id,
            resource,
            blocking_task_id,
            holder,
            CloudResourceContentionPhase::CommitRace,
        ));
    }

    None
}

impl DactylTodoStore {
    pub fn new(context: StorageContext, repository: impl Into<String>) -> Self {
        Self {
            context,
            repository: repository.into(),
            leases: std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub fn custody_fence_for(&self, id: &str) -> Option<LeaseCustodyRecord> {
        self.leases.lock().ok().and_then(|map| map.get(id).cloned())
    }

    fn bridge(&self) -> Result<DactylBridge> {
        Ok(DactylBridge::from_storage_context(
            &self.context,
            memoria_core::data_handler::AccessMode::ReadWrite,
        )?)
    }

    fn read_bridge(&self) -> Result<DactylBridge> {
        Ok(DactylBridge::from_storage_context(
            &self.context,
            memoria_core::data_handler::AccessMode::ReadOnly,
        )?)
    }

    /// Confirm current repository read authorization through an existing
    /// service-owned statement. This performs no writes and grants no future
    /// authority; the service authorizes every subsequent operation again.
    pub fn check_read_access(&self) -> Result<(), crate::core::error::DecapodError> {
        let bridge = DactylBridge::from_storage_context(
            &self.context,
            memoria_core::data_handler::AccessMode::ReadOnly,
        )?;
        bridge
            .read(&Self::get_sql(), &["_decapod_readiness_probe_".into()])
            .map_err(classify_schema_incompatibility)?;
        Ok(())
    }

    fn list_sql() -> String {
        format!("SELECT {TASK_COLUMNS} FROM tasks ORDER BY updated_at DESC, id ASC")
    }

    fn list_bounded_sql(limit: usize) -> String {
        let capped = limit.clamp(1, 1024);
        format!("SELECT {TASK_COLUMNS} FROM tasks ORDER BY updated_at DESC, id ASC LIMIT {capped}")
    }

    fn get_sql() -> String {
        format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = $1")
    }

    fn atomic_mutation(
        bridge: &DactylBridge,
        mutation: Operation,
        event_parameters: Vec<Parameter>,
        task_id: Parameter,
    ) -> Result<AtomicResult> {
        Ok(DactylBridge::atomic(
            bridge,
            &[
                mutation,
                Operation::write(
                    "WITH event_params(event_id, event_ts, task_id, event_type, event_payload, event_actor) AS (
             VALUES ($1, $2, $3, $4, $5, $6)
         )
         INSERT INTO events (event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
         SELECT event_params.event_id,
                event_params.event_ts,
                COALESCE((SELECT MAX(seq) FROM events WHERE stream = 'todo'), 0) + 1,
                'todo',
                'task',
                event_params.task_id,
                event_params.event_type,
                event_params.event_payload,
                event_params.event_actor
         FROM event_params
         WHERE EXISTS (
             SELECT 1 FROM tasks
             WHERE tasks.id = event_params.task_id
               AND tasks.updated_at = event_params.event_ts
               AND (
                   (event_params.event_type = 'task.add' AND tasks.version = 1)
                   OR (event_params.event_type = 'task.claim' AND tasks.status = 'in_progress' AND tasks.assigned_to = event_params.event_actor)
                   OR (event_params.event_type = 'task.release' AND tasks.status = 'open' AND (tasks.assigned_to = '' OR tasks.assigned_to IS NULL))
                   OR (event_params.event_type = 'task.done' AND tasks.status = 'completed' AND tasks.assigned_to = event_params.event_actor)
               )
         )",
                    event_parameters,
                ),
                Operation::read(Self::get_sql(), ::std::vec::Vec::from([task_id])),
            ],
        )?)
    }

    /// Only the immutable creation event proves that this exact request won.
    /// Current task contents can legitimately change after successful creation.
    fn reconcile_add(
        &self,
        bridge: &DactylBridge,
        event_id: &str,
        fingerprint: &str,
        task_id: &str,
    ) -> Result<Option<Task>> {
        let rows = bridge.read("SELECT subject_id, payload FROM events WHERE event_id = $1 AND stream = 'todo' AND event_type = 'task.add'", &[event_id.into()])?;
        let Some(row) = rows.as_slice().first() else {
            return Ok(None);
        };
        let subject: String = row.get("subject_id")?;
        let payload: String = row.get("payload")?;
        let payload: serde_json::Value =
            serde_json::from_str(&payload).map_err(|_| AdapterFailure {
                status: Outcome::BlockedBeforeSubmit,
                kind: FailureKind::Conflict,
            })?;
        if subject != task_id
            || payload
                .get("request_fingerprint")
                .and_then(serde_json::Value::as_str)
                != Some(fingerprint)
        {
            return Err(AdapterFailure {
                status: Outcome::BlockedBeforeSubmit,
                kind: FailureKind::Conflict,
            }
            .into());
        }
        let task = self.task_from_rows(
            bridge
                .read(&Self::get_sql(), &[task_id.into()])
                .map_err(classify_schema_incompatibility)?,
        )?;
        if task.repo_id != self.repository {
            return Err(AdapterFailure {
                status: Outcome::BlockedBeforeSubmit,
                kind: FailureKind::Authorization,
            }
            .into());
        }
        Ok(Some(task))
    }

    fn operation_timestamp() -> String {
        // The timestamp is also the transaction marker used by the portable
        // state-plus-event batch. Millisecond precision (and microsecond wall-clock
        // granularity on macOS) allowed fast concurrent mutations to observe the
        // winning mutation's marker; combine monotonic nanosecond uniqueness with
        // post-state predicates in `atomic_mutation`.
        static LAST_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let wall = u64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos()).unwrap_or(0);
        let mut prev = LAST_NANOS.load(std::sync::atomic::Ordering::Relaxed);
        let next = loop {
            let candidate = wall.max(prev.saturating_add(1));
            match LAST_NANOS.compare_exchange_weak(
                prev,
                candidate,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::Relaxed,
            ) {
                Ok(_) => break candidate,
                Err(actual) => prev = actual,
            }
        };
        let ts = OffsetDateTime::from_unix_timestamp_nanos(i128::from(next))
            .expect("monotonic UTC timestamp is in range");
        crate::core::time::format_rfc3339_nanos(ts).expect("system UTC timestamp is formattable")
    }

    fn task_from_rows(&self, rows: Rows) -> Result<Task> {
        rows.as_slice()
            .first()
            .ok_or_else(|| anyhow!("Dactyl task mutation committed no observable task row"))
            .and_then(|row| task_from_row(row, &self.repository))
    }

    fn require_write(result: &OperationResult, operation: &str) -> Result<()> {
        match result {
            OperationResult::Write(write) if write.affected_rows == 1 => Ok(()),
            OperationResult::Write(write) => Err(crate::core::error::DecapodError::from(memoria_core::data_handler::DactylError::Adapter {
                kind: memoria_core::data_handler::AdapterErrorKind::Conflict, code: None,
                message: format!("Dactyl {operation} changed {} rows; expected exactly one (state conflict or missing task)", write.affected_rows),
            }).into()),
            OperationResult::Rows(_) => Err(crate::core::error::DecapodError::from(memoria_core::data_handler::DactylError::Adapter {
                kind: memoria_core::data_handler::AdapterErrorKind::InvalidOperation, code: None,
                message: format!("Dactyl {operation} returned rows where a write result was required"),
            }).into()),
        }
    }
}

impl DactylTodoStore {
    fn list_tasks_blocking(&self) -> Result<Vec<Task>> {
        let bridge = self.read_bridge()?;
        let rows = bridge
            .read(&Self::list_sql(), &[])
            .map_err(classify_schema_incompatibility)?;
        rows.as_slice()
            .iter()
            .map(|row| task_from_row(row, &self.repository))
            .collect()
    }

    /// Strictly read-only bounded task query used by `observe.*` projections (#2445).
    /// Fails closed if the remote schema omits parity columns or returns rows from
    /// another repository; never falls back to local SQLite.
    pub fn list_tasks_readonly_bounded(&self, limit: usize) -> Result<Vec<Task>> {
        let bridge = self.read_bridge()?;
        let rows = bridge
            .read(&Self::list_bounded_sql(limit), &[])
            .map_err(classify_schema_incompatibility)?;
        rows.as_slice()
            .iter()
            .map(|row| task_from_row(row, &self.repository))
            .collect()
    }

    /// Strictly read-only exact task lookup by ID without scanning unrelated rows (#2881).
    /// Fails closed if the remote schema omits parity columns; never falls back to local SQLite.
    pub fn get_task_readonly(&self, id: &str) -> Result<Option<Task>> {
        self.get_task_blocking(id)
    }

    fn get_task_blocking(&self, id: &str) -> Result<Option<Task>> {
        let bridge = self.read_bridge()?;
        let rows = bridge
            .read(&Self::get_sql(), &[id.into()])
            .map_err(classify_schema_incompatibility)?;
        rows.as_slice()
            .first()
            .map(|row| task_from_row(row, &self.repository))
            .transpose()
    }

    fn add_task_blocking(&self, mut task: Task, actor: String, intent: String) -> Result<Task> {
        if task.id.trim().is_empty() {
            task.id = new_task_id();
        }
        if task.hash.trim().is_empty() {
            task.hash = task_hash(&task.id);
        }
        if task.status.trim().is_empty() {
            task.status = "open".to_string();
        }
        if task.repo_id.trim().is_empty() {
            task.repo_id = self.repository.clone();
        }

        let retry = intent
            .strip_prefix(cloud_todo_operation::INTENT_PREFIX)
            .map(|operation_id| {
                // The same token cannot authorize another repository or payload.
                // Authentication and effective repository scope remain service-owned.
                let request = serde_json::json!({
                    "id": task.id, "repo_id": task.repo_id, "title": task.title,
                    "description": task.description, "tags": task.tags, "status": task.status,
                    "scope": task.scope, "dir_path": task.dir_path, "priority": task.priority,
                    "category": task.category, "ref": task.r#ref, "component": task.component,
                    "depends_on": task.depends_on, "blocks": task.blocks,
                    "intent_anchor": task.intent_anchor,
                    "operation_id": operation_id,
                "endpoint": self.context.route().cloud_uri(),
                "repository": self.repository,
                });
                (
                    format!(
                        "todo_add_{}",
                        cloud_todo_operation::digest(operation_id.as_bytes())
                    ),
                    cloud_todo_operation::digest(request.to_string().as_bytes()),
                )
            });
        if task.repo_id != self.repository {
            return Err(AdapterFailure {
                status: Outcome::BlockedBeforeSubmit,
                kind: FailureKind::Authorization,
            }
            .into());
        }
        let bridge = self.bridge().map_err(|error| {
            let (_, kind) = cloud_todo_operation::anyhow_failure(&error);
            AdapterFailure {
                status: Outcome::BlockedBeforeSubmit,
                kind,
            }
        })?;
        if let Some((event_id, fingerprint)) = &retry {
            match self.reconcile_add(&bridge, event_id, fingerprint, &task.id) {
                Ok(Some(existing)) => return Ok(existing),
                Ok(None) => {}
                Err(error) => {
                    let (_, kind) = cloud_todo_operation::anyhow_failure(&error);
                    return Err(AdapterFailure {
                        status: Outcome::BlockedBeforeSubmit,
                        kind,
                    }
                    .into());
                }
            }
        }
        let ts = Self::operation_timestamp();
        let event_id = retry
            .as_ref()
            .map(|(id, _)| id.clone())
            .unwrap_or_else(|| crate::core::ulid::new_ulid().to_string());
        let mut payload =
            serde_json::json!({ "title": task.title.clone(), "status": task.status.clone() });
        if let Some((_, fingerprint)) = &retry {
            payload["request_fingerprint"] = fingerprint.clone().into();
        }
        let payload = payload.to_string();
        let result = Self::atomic_mutation(
            &bridge,
            Operation::write(
                r#"INSERT INTO tasks (repo_id, id, hash, title, description, tags, owner, status, dir_path, scope, priority, category, "ref", component, depends_on, blocks, intent_anchor, assigned_to, created_at, updated_at, version) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $19, 1)"#,
                vec![
                    task.repo_id.clone().into(),
                    task.id.clone().into(),
                    task.hash.clone().into(),
                    task.title.clone().into(),
                    task.description.clone().unwrap_or_default().into(),
                    task.tags.join(",").into(),
                    Parameter::Text(String::new()),
                    task.status.clone().into(),
                    task.dir_path.clone().into(),
                    task.scope.clone().into(),
                    task.priority.clone().into(),
                    task.category.clone().into(),
                    task.r#ref.clone().into(),
                    task.component.clone().into(),
                    task.depends_on.join(",").into(),
                    task.blocks.join(",").into(),
                    task.intent_anchor.clone().into(),
                    Parameter::Text(String::new()),
                    ts.clone().into(),
                ],
            ),
            vec![
                event_id.into(),
                ts.into(),
                task.id.clone().into(),
                "task.add".into(),
                payload.into(),
                actor.into(),
            ],
            task.id.clone().into(),
        );
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                if let Some(schema_err) = schema_incompatibility_message(&error.to_string()) {
                    return Err(
                        crate::core::error::DecapodError::ValidationError(schema_err).into(),
                    );
                }
                let (_, kind) = cloud_todo_operation::anyhow_failure(&error);
                if !matches!(
                    kind,
                    FailureKind::Authentication | FailureKind::Authorization
                ) && let Some((event_id, fingerprint)) = &retry
                    && let Ok(Some(existing)) =
                        self.reconcile_add(&bridge, event_id, fingerprint, &task.id)
                {
                    return Ok(existing);
                }
                // A dispatched batch error is never evidence of rollback.
                return Err(AdapterFailure {
                    status: Outcome::OutcomeUnknown,
                    kind,
                }
                .into());
            }
        };
        let mut results = result.results;
        let observation = results
            .pop()
            .ok_or_else(|| anyhow!("Dactyl add returned no observation result"))?;
        let write = results
            .first()
            .ok_or_else(|| anyhow!("Dactyl add returned no write result"))?;
        Self::require_write(write, "add")?;
        let event = results
            .get(1)
            .ok_or_else(|| anyhow!("Dactyl add returned no event result"))?;
        Self::require_write(event, "add event")?;
        match observation {
            OperationResult::Rows(rows) => {
                let observed = self.task_from_rows(rows)?;
                if observed.id != task.id || observed.repo_id != task.repo_id {
                    return Err(AdapterFailure {
                        status: Outcome::OutcomeUnknown,
                        kind: FailureKind::BackendValidation,
                    }
                    .into());
                }
                Ok(observed)
            }
            OperationResult::Write(_) => Err(anyhow!(
                "Dactyl add returned a write result for its task observation"
            )),
        }
    }

    fn claim_task_blocking(&self, id: &str, actor: String) -> Result<Task> {
        self.claim_task_with_lease_inner(id, actor, None, None)
    }

    pub fn claim_task_with_lease_blocking(
        &self,
        id: &str,
        actor: String,
        lease_ttl_seconds: u64,
    ) -> Result<Task> {
        self.claim_task_with_lease_inner(id, actor, Some(lease_ttl_seconds), None)
    }

    pub fn claim_task_with_options_blocking(
        &self,
        id: &str,
        actor: String,
        explicit_lease_seconds: Option<u64>,
        intent_anchor: Option<String>,
    ) -> Result<Task> {
        self.claim_task_with_lease_inner(id, actor, explicit_lease_seconds, intent_anchor)
    }

    fn claim_task_with_lease_inner(
        &self,
        id: &str,
        actor: String,
        explicit_lease_seconds: Option<u64>,
        intent_anchor: Option<String>,
    ) -> Result<Task> {
        if let Some(requested) = explicit_lease_seconds
            && !(60..=86400).contains(&requested)
        {
            return Err(anyhow!(
                "CLOUD_LEASE_TTL_INVALID: lease_ttl_seconds must be in 60..=86400, got {requested}"
            ));
        }
        let mut declared_resources: Vec<String> = Vec::new();
        #[cfg(feature = "supabase-cloud")]
        let mut preflight_transport: Option<(
            crate::core::cloud_proof::DactylProofControlTransport,
            String,
        )> = None;
        if let Some(existing) = self.get_task_blocking(id)? {
            declared_resources = parse_and_validate_resource_scopes(id, &existing.scope)
                .map_err(crate::core::error::DecapodError::CloudResourceContention)?;
            #[cfg(feature = "supabase-cloud")]
            if self.context.is_remote()
                && self.context.cloud_datastore() == crate::core::backend::CloudDatastore::Managed
                && !declared_resources.is_empty()
            {
                let (transport, routed) =
                    crate::core::cloud_proof::DactylProofControlTransport::from_storage_context(
                        &self.context,
                    )?;
                if let Some(conflict) = crate::core::cloud_proof::check_shared_resources(
                    &transport,
                    &crate::core::cloud_proof::ResourceCheckRequest {
                        project_id: routed.canonical_name.clone(),
                        resources: declared_resources.clone(),
                        exclude_task_id: Some(id.to_string()),
                    },
                )? {
                    return Err(crate::core::error::DecapodError::CloudResourceContention(
                        Box::new(
                            crate::core::error::CloudResourceContentionDiagnostic::resource_occupied(
                                id,
                                Some(conflict.resource),
                                Some(conflict.task_id),
                                Some(conflict.holder),
                                crate::core::error::CloudResourceContentionPhase::Preflight,
                            ),
                        ),
                    )
                    .into());
                }
                preflight_transport = Some((transport, routed.canonical_name));
            }
        }
        let ttl = explicit_lease_seconds.unwrap_or(1800);
        let ts = Self::operation_timestamp();
        let now_secs = OffsetDateTime::now_utc().unix_timestamp();
        let expires_at_dt = OffsetDateTime::from_unix_timestamp(now_secs + ttl as i64)
            .unwrap_or_else(|_| OffsetDateTime::now_utc());
        let lease_expires_at =
            crate::core::time::format_rfc3339_nanos(expires_at_dt).unwrap_or_else(|_| ts.clone());
        let custody_id = format!("custody_{}", crate::core::ulid::new_ulid().to_lowercase());

        let event_id = crate::core::ulid::new_ulid().to_string();
        let mut payload_obj = serde_json::json!({ "assigned_to": actor });
        if let Some(secs) = explicit_lease_seconds {
            payload_obj["custody_id"] = serde_json::json!(custody_id);
            payload_obj["lease_ttl_seconds"] = serde_json::json!(secs);
            payload_obj["lease_expires_at"] = serde_json::json!(lease_expires_at);
        }
        let trimmed_anchor = intent_anchor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(anchor) = trimmed_anchor {
            payload_obj["intent_anchor"] = serde_json::json!(anchor);
        }
        let payload = payload_obj.to_string();
        let bridge = self.bridge()?;
        let mutation_result = if let Some(anchor) = trimmed_anchor {
            Self::atomic_mutation(
                &bridge,
                Operation::write(
                    "UPDATE tasks SET status = 'in_progress', assigned_to = $1, assigned_at = $2, updated_at = $2, intent_anchor = $3, version = COALESCE(version, 1) + 1 WHERE id = $4 AND status IN ('open', 'pending') AND (assigned_to = '' OR assigned_to IS NULL)",
                    vec![
                        actor.clone().into(),
                        ts.clone().into(),
                        anchor.into(),
                        id.into(),
                    ],
                ),
                vec![
                    event_id.into(),
                    ts.clone().into(),
                    id.into(),
                    "task.claim".into(),
                    payload.into(),
                    actor.clone().into(),
                ],
                id.into(),
            )
        } else {
            Self::atomic_mutation(
                &bridge,
                Operation::write(
                    "UPDATE tasks SET status = 'in_progress', assigned_to = $1, assigned_at = $2, updated_at = $2, version = COALESCE(version, 1) + 1 WHERE id = $3 AND status IN ('open', 'pending') AND (assigned_to = '' OR assigned_to IS NULL)",
                    vec![actor.clone().into(), ts.clone().into(), id.into()],
                ),
                vec![
                    event_id.into(),
                    ts.clone().into(),
                    id.into(),
                    "task.claim".into(),
                    payload.into(),
                    actor.clone().into(),
                ],
                id.into(),
            )
        };
        let result = match mutation_result {
            Ok(res) => res,
            Err(err) => {
                if let Some(dactyl_err) =
                    err.downcast_ref::<memoria_core::data_handler::DactylError>()
                {
                    #[cfg(feature = "supabase-cloud")]
                    let post_conflict = if dactyl_err.adapter_kind()
                        == Some(memoria_core::data_handler::AdapterErrorKind::Conflict)
                        && !declared_resources.is_empty()
                    {
                        preflight_transport
                            .as_ref()
                            .and_then(|(transport, project_id)| {
                                crate::core::cloud_proof::check_shared_resources(
                                    transport,
                                    &crate::core::cloud_proof::ResourceCheckRequest {
                                        project_id: project_id.clone(),
                                        resources: declared_resources.clone(),
                                        exclude_task_id: Some(id.to_string()),
                                    },
                                )
                                .ok()
                                .flatten()
                            })
                    } else {
                        None
                    };
                    #[cfg(not(feature = "supabase-cloud"))]
                    let post_conflict: Option<
                        crate::core::cloud_proof::ResourceConflict,
                    > = None;

                    if let Some(diag) = classify_cloud_claim_mutation_error(
                        id,
                        &declared_resources,
                        dactyl_err,
                        post_conflict.as_ref(),
                    ) {
                        return Err(crate::core::error::DecapodError::CloudResourceContention(
                            Box::new(diag),
                        )
                        .into());
                    }
                }
                return Err(err);
            }
        };
        let mut results = result.results;
        let observation = results
            .pop()
            .ok_or_else(|| anyhow!("Dactyl claim returned no observation result"))?;
        let write = results
            .first()
            .ok_or_else(|| anyhow!("Dactyl claim returned no write result"))?;
        Self::require_write(write, "claim")?;
        let event = results
            .get(1)
            .ok_or_else(|| anyhow!("Dactyl claim returned no event result"))?;
        Self::require_write(event, "claim event")?;
        let claimed = match observation {
            OperationResult::Rows(rows) => self.task_from_rows(rows)?,
            OperationResult::Write(_) => {
                return Err(anyhow!(
                    "Dactyl claim returned a write result for its task observation"
                ));
            }
        };
        if self.context.is_remote() {
            if let Ok(store) = crate::core::cloud_workspace::CloudCustodyStore::machine() {
                let mut meta = store
                    .load_lease_metadata(&self.repository, id)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        crate::core::cloud_workspace::CloudLeaseMetadata::new(
                            &self.repository,
                            id,
                            &actor,
                        )
                    });
                meta.actor = actor;
                meta.scope = Some(claimed.scope.clone());
                meta.intent_anchor = intent_anchor.or(meta.intent_anchor);
                meta.pending_ttl_seconds = Some(ttl as i64);
                meta.task_revision = Some(i64::from(claimed.version).max(1));
                let _ = store.save_lease_metadata(&meta);
            }
        } else if let Ok(mut leases) = self.leases.lock() {
            leases.insert(
                id.to_string(),
                LeaseCustodyRecord {
                    custody_id,
                    fencing_generation: i64::from(claimed.version).max(1),
                    lease_ttl_seconds: ttl,
                    lease_expires_at,
                    heartbeat_at: ts,
                },
            );
        }
        Ok(claimed)
    }

    pub fn renew_task_lease_blocking(
        &self,
        id: &str,
        actor: String,
        lease_ttl_seconds: u64,
    ) -> Result<LeaseCustodyRecord> {
        self.renew_task_lease_with_mode_blocking(id, actor, lease_ttl_seconds, false)
    }

    pub fn renew_task_lease_with_mode_blocking(
        &self,
        id: &str,
        actor: String,
        lease_ttl_seconds: u64,
        heartbeat: bool,
    ) -> Result<LeaseCustodyRecord> {
        if !(60..=86400).contains(&lease_ttl_seconds) {
            return Err(anyhow!(
                "CLOUD_LEASE_TTL_INVALID: lease_ttl_seconds must be in 60..=86400, got {lease_ttl_seconds}"
            ));
        }
        let ttl = lease_ttl_seconds;
        if self.context.is_remote() {
            #[cfg(not(feature = "supabase-cloud"))]
            {
                let _ = (id, actor, ttl, heartbeat);
                return Err(anyhow!(
                    "CLOUD_CAPABILITY_DISABLED: hosted lease renewal requires supabase-cloud"
                ));
            }
            #[cfg(feature = "supabase-cloud")]
            {
                let (transport, routed) =
                    crate::core::cloud_proof::DactylProofControlTransport::from_storage_context(
                        &self.context,
                    )
                    .map_err(|err| anyhow!("{err}"))?;
                let task = self
                    .get_task_blocking(id)?
                    .ok_or_else(|| anyhow!("Task {id} not found for lease renewal"))?;
                if task.status != "in_progress" || task.assignee.as_deref() != Some(actor.as_str())
                {
                    return Err(anyhow!(
                        "LEASE_RENEW_DENIED: task {id} is not actively held by {actor}"
                    ));
                }
                let custody_store = crate::core::cloud_workspace::CloudCustodyStore::machine()
                    .map_err(|err| anyhow!("{err}"))?;
                let mut meta = custody_store
                    .load_lease_metadata(&routed.canonical_name, id)
                    .map_err(|err| anyhow!("{err}"))?
                    .unwrap_or_else(|| {
                        crate::core::cloud_workspace::CloudLeaseMetadata::new(
                            &routed.canonical_name,
                            id,
                            &actor,
                        )
                    });
                let (workspace_id, custody_id, expected_task_revision, expected_fencing_generation) =
                    match (
                        meta.workspace_id.clone(),
                        meta.custody_id.clone(),
                        meta.task_revision,
                        meta.fencing_generation,
                    ) {
                        (Some(ws), Some(cid), Some(rev), Some(fence_gen)) => {
                            (ws, cid, rev, fence_gen)
                        }
                        _ => {
                            return Err(anyhow!(
                                "CLOUD_CUSTODY_UNBOUND: hosted task '{id}' has no bound workspace custody fence; run `decapod workspace ensure` before renewing custody"
                            ));
                        }
                    };
                let op_id = if meta.pending_action.as_deref() == Some("custody_renew")
                    && let Some(existing_op) = meta.pending_operation_id.clone()
                {
                    existing_op
                } else {
                    let fresh =
                        crate::core::cloud_proof::new_uuid_v4().map_err(|err| anyhow!("{err}"))?;
                    meta.pending_operation_id = Some(fresh.clone());
                    meta.pending_action = Some("custody_renew".to_string());
                    let _ = custody_store.save_lease_metadata(&meta);
                    fresh
                };
                let receipt = match crate::core::cloud_proof::custody_renew(
                    &transport,
                    &crate::core::cloud_proof::CustodyRenewRequest {
                        project_id: routed.canonical_name.clone(),
                        operation_id: op_id,
                        task_id: id.to_string(),
                        workspace_id,
                        custody_id: custody_id.clone(),
                        expected_task_revision,
                        expected_fencing_generation,
                        ttl_seconds: ttl as i64,
                        heartbeat,
                    },
                ) {
                    Ok(r) => r,
                    Err(err) => {
                        if !err.to_string().contains("CLOUD_OUTCOME_UNKNOWN") {
                            meta.pending_operation_id = None;
                            meta.pending_action = None;
                            let _ = custody_store.save_lease_metadata(&meta);
                        }
                        return Err(anyhow!("{err}"));
                    }
                };
                meta.task_revision = Some(receipt.task_revision);
                meta.fencing_generation = Some(receipt.fencing_generation);
                meta.expires_at = Some(receipt.expires_at.clone());
                meta.pending_operation_id = None;
                meta.pending_action = None;
                let _ = custody_store.save_lease_metadata(&meta);
                return Ok(LeaseCustodyRecord {
                    custody_id,
                    fencing_generation: receipt.fencing_generation,
                    lease_ttl_seconds: ttl,
                    lease_expires_at: receipt.expires_at,
                    heartbeat_at: Self::operation_timestamp(),
                });
            }
        }
        let task = self
            .get_task_blocking(id)?
            .ok_or_else(|| anyhow!("Task {id} not found for lease renewal"))?;
        if task.status != "in_progress" || task.assignee.as_deref() != Some(actor.as_str()) {
            return Err(anyhow!(
                "LEASE_RENEW_DENIED: task {id} is not actively held by {actor}"
            ));
        }
        let ts = Self::operation_timestamp();
        let now_secs = OffsetDateTime::now_utc().unix_timestamp();
        let expires_at_dt = OffsetDateTime::from_unix_timestamp(now_secs + ttl as i64)
            .unwrap_or_else(|_| OffsetDateTime::now_utc());
        let lease_expires_at =
            crate::core::time::format_rfc3339_nanos(expires_at_dt).unwrap_or_else(|_| ts.clone());
        let prev = self.custody_fence_for(id);
        let custody_id = prev
            .as_ref()
            .map(|r| r.custody_id.clone())
            .unwrap_or_else(|| format!("custody_{}", crate::core::ulid::new_ulid().to_lowercase()));
        let fencing_generation = prev
            .as_ref()
            .map(|r| r.fencing_generation)
            .unwrap_or_else(|| i64::from(task.version));
        let updated = LeaseCustodyRecord {
            custody_id,
            fencing_generation,
            lease_ttl_seconds: ttl,
            lease_expires_at,
            heartbeat_at: ts,
        };
        if let Ok(mut leases) = self.leases.lock() {
            leases.insert(id.to_string(), updated.clone());
        }
        Ok(updated)
    }

    fn release_task_blocking(&self, id: &str, actor: String) -> Result<Task> {
        let ts = Self::operation_timestamp();
        let payload = serde_json::json!({ "released_by": actor }).to_string();
        let event_id = crate::core::ulid::new_ulid().to_string();
        let bridge = self.bridge()?;
        let result = Self::atomic_mutation(
            &bridge,
            Operation::write(
                "UPDATE tasks SET status = 'open', assigned_to = '', assigned_at = NULL, updated_at = $1, version = COALESCE(version, 1) + 1 WHERE id = $2 AND status = 'in_progress' AND assigned_to = $3",
                vec![ts.clone().into(), id.into(), actor.clone().into()],
            ),
            vec![
                event_id.into(),
                ts.into(),
                id.into(),
                "task.release".into(),
                payload.into(),
                actor.into(),
            ],
            id.into(),
        )?;
        let mut results = result.results;
        let observation = results
            .pop()
            .ok_or_else(|| anyhow!("Dactyl release returned no observation result"))?;
        let write = results
            .first()
            .ok_or_else(|| anyhow!("Dactyl release returned no write result"))?;
        Self::require_write(write, "release")?;
        let event = results
            .get(1)
            .ok_or_else(|| anyhow!("Dactyl release returned no event result"))?;
        Self::require_write(event, "release event")?;
        if self.context.is_remote() {
            if let Ok(store) = crate::core::cloud_workspace::CloudCustodyStore::machine() {
                let _ = store.remove_lease_metadata(&self.repository, id);
            }
        } else if let Ok(mut leases) = self.leases.lock() {
            leases.remove(id);
        }
        match observation {
            OperationResult::Rows(rows) => self.task_from_rows(rows),
            OperationResult::Write(_) => Err(anyhow!(
                "Dactyl release returned a write result for its task observation"
            )),
        }
    }

    fn complete_task_blocking(&self, id: &str, actor: String, resolution: String) -> Result<Task> {
        let ts = Self::operation_timestamp();
        let event_id = crate::core::ulid::new_ulid().to_string();
        let payload = serde_json::json!({ "resolution": resolution }).to_string();
        let bridge = self.bridge()?;
        let result = Self::atomic_mutation(
            &bridge,
            Operation::write(
                "UPDATE tasks SET status = 'completed', completed_at = $1, updated_at = $1, version = COALESCE(version, 1) + 1 WHERE id = $2 AND status = 'in_progress' AND assigned_to = $3",
                vec![ts.clone().into(), id.into(), actor.clone().into()],
            ),
            vec![
                event_id.into(),
                ts.into(),
                id.into(),
                "task.done".into(),
                payload.into(),
                actor.into(),
            ],
            id.into(),
        )?;
        let mut results = result.results;
        let observation = results
            .pop()
            .ok_or_else(|| anyhow!("Dactyl complete returned no observation result"))?;
        let write = results
            .first()
            .ok_or_else(|| anyhow!("Dactyl complete returned no write result"))?;
        Self::require_write(write, "complete")?;
        let event = results
            .get(1)
            .ok_or_else(|| anyhow!("Dactyl complete returned no event result"))?;
        Self::require_write(event, "complete event")?;
        match observation {
            OperationResult::Rows(rows) => self.task_from_rows(rows),
            OperationResult::Write(_) => Err(anyhow!(
                "Dactyl complete returned a write result for its task observation"
            )),
        }
    }
}

// Dactyl is a synchronous physical boundary. In particular, its Neon HTTP
// adapter owns a blocking client/runtime that must never be dropped on an
// async executor thread. Keep every physical operation on a blocking worker.
impl DactylTodoStore {
    async fn blocking<T, F>(&self, action: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Result<T> + Send + 'static,
    {
        let store = self.clone();
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::spawn_blocking(move || action(store))
                .await
                .map_err(|_| {
                    anyhow!("Dactyl storage worker did not complete; mutation outcome is unknown")
                })?
        } else {
            action(store)
        }
    }
}

#[async_trait]
impl TodoStore for DactylTodoStore {
    async fn list_tasks(&self) -> Result<Vec<Task>> {
        self.blocking(|store| store.list_tasks_blocking()).await
    }
    async fn get_task(&self, id: &str) -> Result<Option<Task>> {
        let id = id.to_string();
        self.blocking(move |store| store.get_task_blocking(&id))
            .await
    }
    async fn add_task(&self, task: Task, actor: String, intent: String) -> Result<Task> {
        self.blocking(move |store| store.add_task_blocking(task, actor, intent))
            .await
    }
    async fn claim_task(&self, id: &str, actor: String) -> Result<Task> {
        let id = id.to_string();
        self.blocking(move |store| store.claim_task_blocking(&id, actor))
            .await
    }
    async fn claim_task_with_options(
        &self,
        id: &str,
        actor: String,
        lease_seconds: Option<u64>,
        intent_anchor: Option<String>,
    ) -> Result<Task> {
        let id = id.to_string();
        self.blocking(move |store| {
            store.claim_task_with_options_blocking(&id, actor, lease_seconds, intent_anchor)
        })
        .await
    }
    async fn release_task(&self, id: &str, actor: String) -> Result<Task> {
        let id = id.to_string();
        self.blocking(move |store| store.release_task_blocking(&id, actor))
            .await
    }
    async fn complete_task(&self, id: &str, actor: String, resolution: String) -> Result<Task> {
        let id = id.to_string();
        self.blocking(move |store| store.complete_task_blocking(&id, actor, resolution))
            .await
    }
}

fn split_csv_column(raw: Option<String>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

fn require_parity_text_column(
    row: &memoria_core::data_handler::Row,
    column: &str,
) -> Result<Option<String>> {
    row.get::<_, Option<String>>(column).map_err(|error| {
        crate::core::error::DecapodError::ValidationError(format!(
            "REMOTE_TODO_SCHEMA_INCOMPATIBLE: remote tasks row missing required parity column '{column}' ({error}); refusing silent downgrade or local SQLite fallback"
        ))
        .into()
    })
}

fn schema_incompatibility_message(detail: &str) -> Option<String> {
    let lower = detail.to_ascii_lowercase();
    let missing_col = lower.contains("no such column")
        || lower.contains("has no column named")
        || (lower.contains("column") && lower.contains("does not exist"));
    if !missing_col {
        return None;
    }
    let matches_parity = PARITY_TASK_COLUMNS.iter().any(|col| lower.contains(col));
    if matches_parity {
        Some(format!(
            "REMOTE_TODO_SCHEMA_INCOMPATIBLE: remote backend tasks schema lacks required parity columns (ref, component, depends_on, blocks, intent_anchor): {detail}; refusing silent local SQLite fallback"
        ))
    } else {
        None
    }
}

fn classify_schema_incompatibility(
    error: crate::core::error::DecapodError,
) -> crate::core::error::DecapodError {
    if let Some(msg) = schema_incompatibility_message(&error.to_string()) {
        crate::core::error::DecapodError::ValidationError(msg)
    } else {
        error
    }
}

fn task_from_row(row: &memoria_core::data_handler::Row, repository: &str) -> Result<Task> {
    let created_at = parse_timestamp(row.get::<_, Option<String>>("created_at")?.as_deref());
    let updated_at = parse_timestamp(row.get::<_, Option<String>>("updated_at")?.as_deref());
    let tags = split_csv_column(row.get::<_, Option<String>>("tags")?);
    let r#ref = require_parity_text_column(row, "ref")?.unwrap_or_default();
    let component = require_parity_text_column(row, "component")?.unwrap_or_default();
    let depends_on = split_csv_column(require_parity_text_column(row, "depends_on")?);
    let blocks = split_csv_column(require_parity_text_column(row, "blocks")?);
    let intent_anchor = require_parity_text_column(row, "intent_anchor")?.unwrap_or_default();

    Ok(Task {
        id: row.get("id")?,
        repo_id: row
            .get::<_, Option<String>>("repo_id")?
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| repository.to_string()),
        hash: row.get("hash")?,
        title: row.get("title")?,
        description: row.get::<_, Option<String>>("description")?,
        status: row.get("status")?,
        assignee: row.get::<_, Option<String>>("assignee")?,
        scope: row.get("scope")?,
        dir_path: row.get("dir_path")?,
        priority: row.get("priority")?,
        category: row.get("category")?,
        tags,
        r#ref,
        component,
        depends_on,
        blocks,
        intent_anchor,
        created_at: created_at.unwrap_or_else(OffsetDateTime::now_utc),
        updated_at: updated_at.unwrap_or_else(OffsetDateTime::now_utc),
        version: row.get::<_, Option<i64>>("version")?.unwrap_or(1) as i32,
    })
}

fn parse_timestamp(value: Option<&str>) -> Option<OffsetDateTime> {
    value.and_then(|value| {
        crate::core::time::parse_rfc3339(value).ok().or_else(|| {
            PlainDateTime::parse(
                value,
                time::macros::format_description!(
                    "[year]-[month]-[day] [hour]:[minute]:[second][optional [.[subsecond]]]"
                ),
            )
            .ok()
            .map(PlainDateTime::assume_utc)
        })
    })
}

fn new_task_id() -> String {
    format!(
        "todo_{}",
        crate::core::ulid::new_ulid()
            .to_string()
            .to_ascii_lowercase()
    )
}

fn task_hash(id: &str) -> String {
    id.split_once('_')
        .map(|(_, suffix)| suffix)
        .unwrap_or(id)
        .chars()
        .take(6)
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/core/dactyl_todo_tests.rs"]
mod tests;
