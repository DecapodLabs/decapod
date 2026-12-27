use async_trait::async_trait;
use decapod::core::cloud_proof::ResourceConflict;
use decapod::core::cloud_todo_operation::{FailureKind, failure_kind};
use decapod::core::dactyl_todo::{
    classify_cloud_claim_mutation_error, parse_and_validate_resource_scopes,
};
use decapod::core::error::{
    CloudResourceContentionCode, CloudResourceContentionDiagnostic, CloudResourceContentionPhase,
    DecapodError,
};
use decapod::core::storage::{Task, TodoStore};
use decapod::core::todo::{ClaimMode, TodoCommand, run_cloud_todo_command_with_store};
use memoria_core::data_handler::{AdapterErrorKind, DactylError};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use time::OffsetDateTime;

fn adapter_error(kind: AdapterErrorKind, code: &str, message: &str) -> DactylError {
    DactylError::Adapter {
        kind,
        code: Some(code.to_string()),
        message: message.to_string(),
    }
}

fn make_task(id: &str, scope: &str) -> Task {
    let now = OffsetDateTime::now_utc();
    Task {
        id: id.to_string(),
        repo_id: "DecapodLabs/contention-2067".to_string(),
        hash: "01ma20".to_string(),
        title: format!("Task {id}"),
        description: Some(String::new()),
        status: "open".to_string(),
        assignee: None,
        scope: scope.to_string(),
        dir_path: ".".to_string(),
        priority: "high".to_string(),
        category: "code".to_string(),
        tags: vec![],
        r#ref: String::new(),
        component: String::new(),
        depends_on: vec![],
        blocks: vec![],
        intent_anchor: String::new(),
        created_at: now,
        updated_at: now,
        version: 1,
    }
}

#[derive(Clone, Copy)]
enum ForcedClaimFailure {
    None,
    CommitRaceOccupied,
    CommitRaceInvalidScope,
    AuthorizationDenied,
    Unavailable,
    DroppedResponseTimeout,
}

struct MockCloudResourceStore {
    tasks: Arc<Mutex<BTreeMap<String, Task>>>,
    reservations: Arc<Mutex<BTreeMap<String, (String, String)>>>,
    claim_events: Arc<AtomicUsize>,
    mutation_batches: Arc<AtomicUsize>,
    forced_failure: Arc<Mutex<ForcedClaimFailure>>,
}

impl MockCloudResourceStore {
    fn new(initial: Vec<Task>) -> Self {
        let mut map = BTreeMap::new();
        for t in initial {
            map.insert(t.id.clone(), t);
        }
        Self {
            tasks: Arc::new(Mutex::new(map)),
            reservations: Arc::new(Mutex::new(BTreeMap::new())),
            claim_events: Arc::new(AtomicUsize::new(0)),
            mutation_batches: Arc::new(AtomicUsize::new(0)),
            forced_failure: Arc::new(Mutex::new(ForcedClaimFailure::None)),
        }
    }

    fn set_forced_failure(&self, failure: ForcedClaimFailure) {
        *self.forced_failure.lock().unwrap() = failure;
    }

    fn mutation_batch_count(&self) -> usize {
        self.mutation_batches.load(Ordering::SeqCst)
    }

    fn claim_event_count(&self) -> usize {
        self.claim_events.load(Ordering::SeqCst)
    }

    fn reservation_count(&self) -> usize {
        self.reservations.lock().unwrap().len()
    }
}

#[async_trait]
impl TodoStore for MockCloudResourceStore {
    async fn add_task(&self, task: Task, _actor: String, _intent: String) -> anyhow::Result<Task> {
        self.tasks
            .lock()
            .unwrap()
            .insert(task.id.clone(), task.clone());
        Ok(task)
    }

    async fn claim_task(&self, id: &str, actor: String) -> anyhow::Result<Task> {
        let existing = self
            .tasks
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("task {id} not found"))?;

        // 1. Preflight scope validation (zero mutation batches submitted on malformed scope).
        let resources = parse_and_validate_resource_scopes(id, &existing.scope)
            .map_err(DecapodError::CloudResourceContention)?;

        // 2. Preflight visible incumbent check (zero mutation batches submitted when occupied).
        let forced = *self.forced_failure.lock().unwrap();
        if matches!(forced, ForcedClaimFailure::None) {
            let reservations = self.reservations.lock().unwrap();
            for res in &resources {
                if let Some((holder_task, holder_actor)) = reservations.get(res)
                    && holder_task != id
                {
                    return Err(DecapodError::CloudResourceContention(Box::new(
                        CloudResourceContentionDiagnostic::resource_occupied(
                            id,
                            Some(res.clone()),
                            Some(holder_task.clone()),
                            Some(holder_actor.clone()),
                            CloudResourceContentionPhase::Preflight,
                        ),
                    ))
                    .into());
                }
            }
        }

        // 3. Submit single atomic mutation batch.
        self.mutation_batches.fetch_add(1, Ordering::SeqCst);

        match forced {
            ForcedClaimFailure::CommitRaceOccupied => {
                // Simulate clear preflight followed by server HTTP 409 resource_occupied with
                // an unredacted private remote detail string that must never leak.
                let err = adapter_error(
                    AdapterErrorKind::Conflict,
                    "resource_occupied",
                    "INTERNAL_PG_DETAIL_DO_NOT_LEAK: duplicate key violates idx_res",
                );
                let post_conflict = resources.first().and_then(|res| {
                    self.reservations
                        .lock()
                        .unwrap()
                        .get(res)
                        .map(|(tid, holder)| ResourceConflict {
                            resource: res.clone(),
                            task_id: tid.clone(),
                            holder: holder.clone(),
                            expires_at: None,
                        })
                });
                if let Some(diag) = classify_cloud_claim_mutation_error(
                    id,
                    &resources,
                    &err,
                    post_conflict.as_ref(),
                ) {
                    return Err(DecapodError::CloudResourceContention(Box::new(diag)).into());
                }
                return Err(err.into());
            }
            ForcedClaimFailure::CommitRaceInvalidScope => {
                let err = adapter_error(
                    AdapterErrorKind::InvalidOperation,
                    "invalid_resource_scope",
                    "INTERNAL_PARSER_TRACE_DO_NOT_LEAK",
                );
                if let Some(diag) = classify_cloud_claim_mutation_error(id, &resources, &err, None)
                {
                    return Err(DecapodError::CloudResourceContention(Box::new(diag)).into());
                }
                return Err(err.into());
            }
            ForcedClaimFailure::AuthorizationDenied => {
                let err = adapter_error(
                    AdapterErrorKind::Authorization,
                    "repository_access_denied",
                    "caller lacks repository write seat",
                );
                assert!(
                    classify_cloud_claim_mutation_error(id, &resources, &err, None).is_none(),
                    "authorization errors must never be misclassified as resource contention"
                );
                return Err(err.into());
            }
            ForcedClaimFailure::Unavailable => {
                let err = adapter_error(
                    AdapterErrorKind::Unavailable,
                    "service_unavailable",
                    "upstream maintenance",
                );
                assert!(
                    classify_cloud_claim_mutation_error(id, &resources, &err, None).is_none(),
                    "unavailable errors must never be misclassified as resource contention"
                );
                return Err(err.into());
            }
            ForcedClaimFailure::DroppedResponseTimeout => {
                let err = adapter_error(
                    AdapterErrorKind::Timeout,
                    "transport_timeout",
                    "response dropped after write submission",
                );
                assert!(
                    classify_cloud_claim_mutation_error(id, &resources, &err, None).is_none(),
                    "dropped/timeout unknown outcomes must never be misclassified as resource contention"
                );
                return Err(err.into());
            }
            ForcedClaimFailure::None => {}
        }

        let mut reservations = self.reservations.lock().unwrap();
        for res in &resources {
            reservations.insert(res.clone(), (id.to_string(), actor.clone()));
        }
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks.get_mut(id).unwrap();
        task.status = "in_progress".to_string();
        task.assignee = Some(actor);
        task.version += 1;
        self.claim_events.fetch_add(1, Ordering::SeqCst);
        Ok(task.clone())
    }

    async fn release_task(&self, id: &str, _actor: String) -> anyhow::Result<Task> {
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks.get_mut(id).unwrap();
        task.status = "open".to_string();
        task.assignee = None;
        self.reservations
            .lock()
            .unwrap()
            .retain(|_, (tid, _)| tid != id);
        Ok(task.clone())
    }

    async fn complete_task(&self, id: &str, _actor: String, _note: String) -> anyhow::Result<Task> {
        let mut tasks = self.tasks.lock().unwrap();
        let task = tasks.get_mut(id).unwrap();
        task.status = "done".to_string();
        self.reservations
            .lock()
            .unwrap()
            .retain(|_, (tid, _)| tid != id);
        Ok(task.clone())
    }

    async fn list_tasks(&self) -> anyhow::Result<Vec<Task>> {
        Ok(self.tasks.lock().unwrap().values().cloned().collect())
    }

    async fn get_task(&self, id: &str) -> anyhow::Result<Option<Task>> {
        Ok(self.tasks.lock().unwrap().get(id).cloned())
    }
}

#[test]
fn preflight_incumbent_malformed_scope_and_disjoint_claims_preserve_typed_outcomes() {
    let tmp = TempDir::new().unwrap();
    let store = MockCloudResourceStore::new(vec![
        make_task("task-holder", "resource:integration:master"),
        make_task("task-contender", "resource:integration:master"),
        make_task("task-disjoint", "resource:docs:site"),
        make_task("task-malformed", "resource: , resource:valid"),
    ]);

    // 1. Holder claims `resource:integration:master` cleanly.
    let ok = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-holder".to_string(),
            agent: Some("agent-a".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap();
    assert_eq!(ok["status"], "ok");
    assert_eq!(store.reservation_count(), 1);
    assert_eq!(store.claim_event_count(), 1);
    assert_eq!(store.mutation_batch_count(), 1);

    // 2. Contender hits visible preflight incumbent -> typed resource_occupied, ZERO extra mutation batches.
    let err = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-contender".to_string(),
            agent: Some("agent-b".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap_err();
    assert_eq!(failure_kind(&err), FailureKind::Conflict);
    let DecapodError::CloudResourceContention(diag) = err else {
        panic!("expected CloudResourceContention, got {err:?}");
    };
    assert_eq!(
        diag.error_code,
        CloudResourceContentionCode::ResourceOccupied
    );
    assert_eq!(diag.phase, CloudResourceContentionPhase::Preflight);
    assert_eq!(diag.conflict_class, "shared_resource");
    assert!(diag.blocking);
    assert!(!diag.authority_granted);
    assert!(!diag.local_fallback);
    assert_eq!(
        diag.resource.as_deref(),
        Some("resource:integration:master")
    );
    assert_eq!(diag.blocking_task_id.as_deref(), Some("task-holder"));
    assert_eq!(diag.holder.as_deref(), Some("agent-a"));
    assert!(diag.to_string().contains("SHARED_RESOURCE_OCCUPIED"));
    assert_eq!(
        store.mutation_batch_count(),
        1,
        "preflight refusal must submit 0 batches"
    );
    assert_eq!(store.reservation_count(), 1);
    assert_eq!(store.claim_event_count(), 1);

    // 3. Malformed scope fails closed at preflight -> typed invalid_resource_scope, ZERO mutation batches.
    let err = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-malformed".to_string(),
            agent: Some("agent-b".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap_err();
    assert_eq!(failure_kind(&err), FailureKind::BackendValidation);
    let DecapodError::CloudResourceContention(diag) = err else {
        panic!("expected CloudResourceContention, got {err:?}");
    };
    assert_eq!(
        diag.error_code,
        CloudResourceContentionCode::InvalidResourceScope
    );
    assert_eq!(diag.phase, CloudResourceContentionPhase::Preflight);
    assert!(!diag.authority_granted);
    assert!(!diag.local_fallback);
    assert_eq!(store.mutation_batch_count(), 1);

    // 4. Disjoint resource succeeds independently.
    let disjoint = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-disjoint".to_string(),
            agent: Some("agent-b".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap();
    assert_eq!(disjoint["status"], "ok");
    assert_eq!(store.reservation_count(), 2);
    assert_eq!(store.claim_event_count(), 2);
    assert!(
        !tmp.path().join(".decapod/data/decapod.db").exists(),
        "zero local SQLite fallback permitted"
    );
}

#[test]
fn commit_time_race_redacts_remote_details_and_preserves_distinct_non_conflict_outcomes() {
    let tmp = TempDir::new().unwrap();
    let store = MockCloudResourceStore::new(vec![
        make_task("task-winner", "resource:release:cut"),
        make_task("task-racer", "resource:release:cut"),
    ]);

    // Winner claims first.
    run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-winner".to_string(),
            agent: Some("agent-win".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap();
    assert_eq!(store.mutation_batch_count(), 1);

    // 1. Forced commit-time 409 resource_occupied race: exactly 1 batch submitted,
    //    typed CommitRace diagnostic returned, private remote DB detail redacted!
    store.set_forced_failure(ForcedClaimFailure::CommitRaceOccupied);
    let err = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-racer".to_string(),
            agent: Some("agent-lose".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap_err();
    let DecapodError::CloudResourceContention(diag) = err else {
        panic!("expected CloudResourceContention, got {err:?}");
    };
    assert_eq!(
        diag.error_code,
        CloudResourceContentionCode::ResourceOccupied
    );
    assert_eq!(diag.phase, CloudResourceContentionPhase::CommitRace);
    assert_eq!(diag.blocking_task_id.as_deref(), Some("task-winner"));
    assert_eq!(diag.holder.as_deref(), Some("agent-win"));
    let json = serde_json::to_string(&diag).unwrap();
    assert!(!json.contains("INTERNAL_PG_DETAIL_DO_NOT_LEAK"));
    assert!(!diag.to_string().contains("INTERNAL_PG_DETAIL_DO_NOT_LEAK"));
    assert_eq!(
        store.mutation_batch_count(),
        2,
        "exactly one batch submitted on race"
    );
    assert_eq!(
        store.claim_event_count(),
        1,
        "no second claim event recorded"
    );

    // 2. Commit-time invalid_resource_scope redacts remote parser trace.
    store.set_forced_failure(ForcedClaimFailure::CommitRaceInvalidScope);
    let err = run_cloud_todo_command_with_store(
        tmp.path(),
        &TodoCommand::Claim {
            id: "task-racer".to_string(),
            agent: Some("agent-lose".to_string()),
            mode: ClaimMode::Exclusive,
            lease_seconds: Some(600),
            intent_anchor: None,
        },
        &store,
    )
    .unwrap_err();
    let DecapodError::CloudResourceContention(diag) = err else {
        panic!("expected CloudResourceContention, got {err:?}");
    };
    assert_eq!(
        diag.error_code,
        CloudResourceContentionCode::InvalidResourceScope
    );
    assert_eq!(diag.phase, CloudResourceContentionPhase::CommitRace);
    assert!(
        !diag
            .to_string()
            .contains("INTERNAL_PARSER_TRACE_DO_NOT_LEAK")
    );

    // 3. Distinct preservation: Authorization, Unavailable, and DroppedResponseTimeout
    //    must NEVER be classified as CloudResourceContention and must never replay.
    for (forced, expected_kind) in [
        (
            ForcedClaimFailure::AuthorizationDenied,
            FailureKind::Authorization,
        ),
        (ForcedClaimFailure::Unavailable, FailureKind::Unavailable),
        (
            ForcedClaimFailure::DroppedResponseTimeout,
            FailureKind::Transport,
        ),
    ] {
        let before_batches = store.mutation_batch_count();
        store.set_forced_failure(forced);
        let err = run_cloud_todo_command_with_store(
            tmp.path(),
            &TodoCommand::Claim {
                id: "task-racer".to_string(),
                agent: Some("agent-lose".to_string()),
                mode: ClaimMode::Exclusive,
                lease_seconds: Some(600),
                intent_anchor: None,
            },
            &store,
        )
        .unwrap_err();
        assert!(
            !matches!(err, DecapodError::CloudResourceContention(_)),
            "non-contention error must stay distinct: {err:?}"
        );
        assert_eq!(
            store.mutation_batch_count(),
            before_batches + 1,
            "must not silently replay"
        );
        let observed = failure_kind(&err);
        assert!(
            observed == expected_kind
                || matches!(
                    (expected_kind, observed),
                    (
                        FailureKind::Transport,
                        FailureKind::Unavailable | FailureKind::Unknown
                    )
                ),
            "expected {expected_kind:?}, got {observed:?} for {err:?}"
        );
    }

    assert!(
        !tmp.path().join(".decapod/data/decapod.db").exists(),
        "zero local SQLite fallback permitted"
    );
}
