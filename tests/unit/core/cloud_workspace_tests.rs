use super::*;
use crate::core::container_signer::HostContainerSignerServer;
use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::tempdir;

struct MockCustodyTransport {
    writes: RefCell<Vec<(String, JsonValue)>>,
    reads: RefCell<Vec<(String, JsonValue)>>,
    next_write: RefCell<Vec<Result<JsonValue, CloudControlError>>>,
    next_read: RefCell<Vec<Result<JsonValue, CloudControlError>>>,
}

impl MockCustodyTransport {
    fn new() -> Self {
        Self {
            writes: RefCell::new(Vec::new()),
            reads: RefCell::new(Vec::new()),
            next_write: RefCell::new(Vec::new()),
            next_read: RefCell::new(Vec::new()),
        }
    }

    fn push_write(&self, r: Result<JsonValue, CloudControlError>) {
        self.next_write.borrow_mut().push(r);
    }

    fn push_read(&self, r: Result<JsonValue, CloudControlError>) {
        self.next_read.borrow_mut().push(r);
    }
}

impl ProofControlTransport for MockCustodyTransport {
    fn write_control(
        &self,
        op_name: &str,
        payload: &JsonValue,
    ) -> Result<JsonValue, CloudControlError> {
        self.writes
            .borrow_mut()
            .push((op_name.to_string(), payload.clone()));
        self.next_write.borrow_mut().remove(0)
    }

    fn read_control(
        &self,
        op_name: &str,
        payload: &JsonValue,
    ) -> Result<JsonValue, CloudControlError> {
        self.reads
            .borrow_mut()
            .push((op_name.to_string(), payload.clone()));
        self.next_read.borrow_mut().remove(0)
    }
}

#[test]
fn custody_bind_persists_operation_id_before_submit_and_reconciles_lost_ack() {
    let tmp = tempdir().unwrap();
    let main_root = tmp.path().join("repo");
    let wt = main_root.join(".decapod/workspaces/agent-w2-feat_01cloud");
    fs::create_dir_all(&wt).unwrap();
    let store = CloudCustodyStore::at(tmp.path().join("custody"));
    let transport = MockCustodyTransport::new();

    let params = CloudCustodyBindParams {
        origin: "https://service.example".into(),
        project_id: "DecapodLabs/dactyl".into(),
        repository: None,
        task_id: "feat_01cloud".into(),
        task_title: "Hosted custody test".into(),
        native_task_version: 3,
        workspace_id: "ws_1234".into(),
        worktree_path: wt.clone(),
        branch: "agent/w2/feat_01cloud-work".into(),
        actor: "agy-w2".into(),
        ttl_seconds: 600,
        invocation_id: Some("inv_01abc".into()),
        container_expected: true,
    };

    // First attempt: custody_bind returns OutcomeUnknown AND get_operation is temporarily unavailable.
    transport.push_write(Err(CloudControlError {
        http_status: None,
        code: "outcome_unknown".into(),
        detail: "tcp reset".into(),
        kind: CloudControlDenialKind::OutcomeUnknown,
    }));
    transport.push_read(Err(CloudControlError {
        http_status: None,
        code: "transport_timeout".into(),
        detail: "read timed out".into(),
        kind: CloudControlDenialKind::Unavailable,
    }));

    let err = custody_bind_or_reconcile(&transport, &store, &main_root, &params).unwrap_err();
    assert!(!err.to_string().is_empty());

    let saved = store
        .load(&main_root, &wt)
        .unwrap()
        .expect("pending record preserved");
    let pending_op = saved
        .pending_operation_id
        .clone()
        .expect("operation_id persisted before submit");
    let pending_custody = saved.custody_id.clone();
    assert_eq!(transport.writes.borrow().len(), 1);
    assert_eq!(
        transport.writes.borrow()[0].1["operation_id"].as_str(),
        Some(pending_op.as_str())
    );

    // Second invocation (after lost response): reconciles via `get_operation` WITHOUT repeating `custody_bind`,
    // validates identity, and confirms the active fence with `get_custody`.
    let future = crate::core::time::format_rfc3339_nanos(
        time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    )
    .unwrap();
    transport.push_read(Ok(json!({
        "found": true,
        "receipt": {
            "version": 1,
            "profile": "candidate-acceptance-v1",
            "status": "custody_bound",
            "operation_id": pending_op,
            "project_id": "DecapodLabs/dactyl",
            "task_id": "feat_01cloud",
            "workspace_id": "ws_1234",
            "custody_id": pending_custody,
            "task_revision": 3,
            "fencing_generation": 9,
            "authority_generation": 2,
            "expires_at": future,
        }
    })));
    transport.push_read(Ok(json!({
        "version": 1,
        "profile": "candidate-acceptance-v1",
        "status": "custody_current",
        "project_id": "DecapodLabs/dactyl",
        "task_id": "feat_01cloud",
        "workspace_id": "ws_1234",
        "custody_id": pending_custody,
        "task_revision": 3,
        "fencing_generation": 9,
        "authority_generation": 2,
        "expires_at": future,
    })));

    let (bound, receipt) = custody_bind_or_reconcile(&transport, &store, &main_root, &params)
        .expect("second invocation must reconcile pending operation cleanly");
    assert_eq!(
        transport.writes.borrow().len(),
        1,
        "must not double-submit custody_bind"
    );
    assert_eq!(receipt.task_revision, 3);
    assert_eq!(receipt.fencing_generation, 9);
    assert!(bound.pending_operation_id.is_none());

    // Subsequent drift in native_task_version must fail closed before reusing the fence.
    let mut drifted = params.clone();
    drifted.native_task_version = 4;
    let drift_err =
        custody_bind_or_reconcile(&transport, &store, &main_root, &drifted).unwrap_err();
    assert!(drift_err.to_string().contains("CLOUD_CUSTODY_DRIFT"));
}

struct MockAdmission {
    allow: AtomicBool,
    calls: Mutex<Vec<String>>,
}

impl ContainerAdmissionVerifier for MockAdmission {
    fn verify_admission(
        &self,
        _worktree_path: &Path,
        invocation_id: &str,
    ) -> Result<String, DecapodError> {
        self.calls.lock().unwrap().push(invocation_id.to_string());
        if self.allow.load(Ordering::SeqCst) {
            Ok("a".repeat(64))
        } else {
            Err(DecapodError::ValidationError(
                "CLOUD_CONTAINER_ADMISSION_DENIED: replacement container or host-only run detected"
                    .into(),
            ))
        }
    }
}

struct MockRelayExecutor {
    calls: Mutex<Vec<(ContainerRelayOperation, String, JsonValue)>>,
}

impl CloudRelayExecutor for MockRelayExecutor {
    fn execute(
        &self,
        operation: ContainerRelayOperation,
        rpc_op: &str,
        payload: &JsonValue,
    ) -> Result<JsonValue, DecapodError> {
        self.calls
            .lock()
            .unwrap()
            .push((operation, rpc_op.to_string(), payload.clone()));
        Ok(json!({
            "version": 1,
            "profile": "candidate-acceptance-v1",
            "status": "custody_current",
            "project_id": payload["project_id"],
            "task_id": payload["task_id"],
            "workspace_id": payload["workspace_id"],
            "custody_id": payload["custody_id"],
            "task_revision": 2,
            "fencing_generation": 7,
            "authority_generation": 1,
            "expires_at": crate::core::time::format_rfc3339_nanos(
                time::OffsetDateTime::now_utc() + time::Duration::hours(1)
            ).unwrap(),
        }))
    }
}

#[test]
fn host_cloud_relay_enforces_container_admission_scope_and_allowlist() {
    use crate::core::container_signer::{ContainerSignerPolicy, WorkspaceCredentialsConfig};

    let tmp = tempdir().unwrap();
    let wt = tmp.path().join("wt");
    fs::create_dir_all(&wt).unwrap();
    let sock_path = tmp.path().join("relay.sock");

    let admission = Arc::new(MockAdmission {
        allow: AtomicBool::new(true),
        calls: Mutex::new(Vec::new()),
    });
    let executor = Arc::new(MockRelayExecutor {
        calls: Mutex::new(Vec::new()),
    });
    let relay_handler = Arc::new(HostCloudRelayHandler {
        project_id: "DecapodLabs/dactyl".into(),
        repository: None,
        workspace_id: "ws_relay_1".into(),
        worktree_path: wt.clone(),
        task_id: "feat_relay".into(),
        custody_id: "custody_relay".into(),
        invocation_id: "inv_relay".into(),
        admission: Some(admission.clone()),
        executor: executor.clone(),
    });
    let policy = ContainerSignerPolicy {
        allowed_repository: "DecapodLabs/dactyl".into(),
        allowed_origin: "https://service.example".into(),
        allowed_agent_id: "agy-w2".into(),
        credentials: WorkspaceCredentialsConfig::default(),
        session_expires_at: 0,
        revoked: Arc::new(AtomicBool::new(false)),
        device_key_store: None,
        access_token_digest: None,
    };
    let _server =
        HostContainerSignerServer::bind_with_relay(&sock_path, policy, Some(relay_handler))
            .expect("bind relay server");

    let relay_transport = RelayProofControlTransport::new(
        sock_path.clone(),
        "inv_relay".into(),
        "ws_relay_1".into(),
        "DecapodLabs/dactyl".into(),
        "feat_relay".into(),
        "custody_relay".into(),
    );
    let receipt = custody_get(
        &relay_transport,
        &CustodyGetRequest {
            project_id: "DecapodLabs/dactyl".into(),
            task_id: "feat_relay".into(),
            workspace_id: "ws_relay_1".into(),
            custody_id: "custody_relay".into(),
            task_revision: 2,
            fencing_generation: 7,
        },
    )
    .expect("authorized container relay custody check must succeed");
    assert_eq!(receipt.fencing_generation, 7);
    assert_eq!(executor.calls.lock().unwrap().len(), 1);
    assert_eq!(admission.calls.lock().unwrap().len(), 1);

    // Cross-project or non-allowlisted operations must fail closed before reaching executor.
    let cross_project = RelayProofControlTransport::new(
        sock_path.clone(),
        "inv_relay".into(),
        "ws_relay_1".into(),
        "ForeignOrg/other".into(),
        "feat_relay".into(),
        "custody_relay".into(),
    );
    assert!(
        cross_project
            .read_control(
                PROOF_ACCEPTANCE_READ_OP,
                &json!({"project_id": "ForeignOrg/other"})
            )
            .is_err()
    );
    let non_allowlisted = request_relay_via_socket(
        &sock_path,
        &ContainerRelayRequest {
            kind: "cloud_relay".into(),
            invocation_id: "inv_relay".into(),
            workspace_id: "ws_relay_1".into(),
            project_id: "DecapodLabs/dactyl".into(),
            repository: None,
            task_id: "feat_relay".into(),
            custody_id: "custody_relay".into(),
            operation: ContainerRelayOperation::ProofControlWrite,
            rpc_op: "device-revoke".into(),
            payload: json!({"action": "revoke_all"}),
        },
    )
    .unwrap();
    assert!(!non_allowlisted.ok);
    assert_eq!(
        non_allowlisted.code.as_deref(),
        Some("CLOUD_CONTAINER_ADMISSION_DENIED")
    );
    assert_eq!(executor.calls.lock().unwrap().len(), 1);

    // Replacement container / host-only failure must block relay even for valid scope.
    admission.allow.store(false, Ordering::SeqCst);
    let err = custody_get(
        &relay_transport,
        &CustodyGetRequest {
            project_id: "DecapodLabs/dactyl".into(),
            task_id: "feat_relay".into(),
            workspace_id: "ws_relay_1".into(),
            custody_id: "custody_relay".into(),
            task_revision: 2,
            fencing_generation: 7,
        },
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("CLOUD_ENTITLEMENT_DENIED")
            || err.to_string().contains("CLOUD_CONTAINER_ADMISSION_DENIED"),
        "unexpected error: {err}"
    );
    assert_eq!(executor.calls.lock().unwrap().len(), 1);
}

#[test]
fn cloud_container_launch_command_contains_only_non_secret_handoff_and_no_sqlite() {
    let tmp = tempdir().unwrap();
    let main_repo = tmp.path().join("repo");
    let wt = main_repo.join(".decapod/workspaces/wt-cloud");
    fs::create_dir_all(main_repo.join(".git")).unwrap();
    fs::create_dir_all(&wt).unwrap();
    let record = CloudCustodyRecord {
        version: 1,
        origin: "https://service.example".into(),
        project_id: "DecapodLabs/dactyl".into(),
        repository: Some("DecapodLabs/dactyl".into()),
        task_id: "feat_123".into(),
        task_title: "Cloud task".into(),
        native_task_version: 2,
        workspace_id: "ws_123".into(),
        worktree_path: wt.clone(),
        branch: "agent/w2/feat_123".into(),
        actor: "agy-w2".into(),
        custody_id: "custody_123".into(),
        pending_operation_id: None,
        pending_custody_id: None,
        pending_native_task_version: None,
        task_revision: Some(2),
        fencing_generation: Some(4),
        expires_at: None,
        invocation_id: Some("inv_123".into()),
        container_expected: true,
        container_runtime: Some("docker".into()),
        container_name: None,
        container_id: None,
    };
    let sock = tmp.path().join("relay.sock");
    let cmd = cloud_container_workspace_launch_command(
        &main_repo,
        &wt,
        "docker",
        "decapod:test",
        "inv_123",
        &record,
        Some(&sock),
    )
    .expect("build cloud launch cmd");
    assert!(cmd.contains("DATASTORE=supabase"));
    assert!(cmd.contains("DECAPOD_CLOUD_CONTAINER_RELAY=1"));
    assert!(cmd.contains("DECAPOD_CLOUD_REPOSITORY=DecapodLabs/dactyl"));
    assert!(cmd.contains("DECAPOD_CLOUD_TASK_ID=feat_123"));
    assert!(cmd.contains("DECAPOD_CLOUD_CUSTODY_ID=custody_123"));
    assert!(cmd.contains("DECAPOD_CLOUD_INVOCATION_ID=inv_123"));
    assert!(!cmd.contains("DECAPOD_LOCAL_ONLY=1"));
    assert!(!cmd.contains("decapod.db"));
    assert!(!cmd.contains("database backup"));
}

#[test]
fn routed_uuid_pair_project_ids_are_compatible_while_foreign_slugs_are_rejected() {
    let identity = RepositoryIdentity {
        canonical_name: "DecapodLabs/darkmatter".into(),
        owner: "DecapodLabs".into(),
        repository: "darkmatter".into(),
        remote_url: "https://github.com/DecapodLabs/darkmatter.git".into(),
    };
    assert!(is_compatible_cloud_project_id(
        "DecapodLabs/darkmatter",
        &identity
    ));
    assert!(is_compatible_cloud_project_id(
        "a39a9ec5-96b5-4042-9fd7-5d81c43826b6/fea1d0ab-8af7-40ed-b7e1-ab5273f992f7",
        &identity
    ));
    assert!(!is_compatible_cloud_project_id(
        "ForeignOrg/other",
        &identity
    ));
    assert!(!is_compatible_cloud_project_id(
        "a39a9ec5-96b5-4042-9fd7-5d81c43826b6/not-a-uuid",
        &identity
    ));
    assert!(!is_compatible_cloud_project_id(
        "a39a9ec5-96b5-4042-9fd7-5d81c43826b6/fea1d0ab-8af7-40ed-b7e1-ab5273f992f7/extra",
        &identity
    ));
    assert!(!is_compatible_cloud_project_id("", &identity));
}

#[test]
fn two_distinct_uuid_routed_projects_cannot_exchange_authoring_custody() {
    const PROJ_A: &str =
        "11111111-1111-4111-8111-111111111111/22222222-2222-4222-8222-222222222222";
    const PROJ_B: &str =
        "33333333-3333-4333-8333-333333333333/44444444-4444-4444-8444-444444444444";

    let repo_a = RepositoryIdentity {
        canonical_name: "DecapodLabs/darkmatter".into(),
        owner: "DecapodLabs".into(),
        repository: "darkmatter".into(),
        remote_url: "https://github.com/DecapodLabs/darkmatter.git".into(),
    };
    let routed_a = RepositoryIdentity {
        canonical_name: PROJ_A.into(),
        owner: "11111111-1111-4111-8111-111111111111".into(),
        repository: "22222222-2222-4222-8222-222222222222".into(),
        remote_url: repo_a.remote_url.clone(),
    };

    let tmp = tempdir().unwrap();
    let wt_a = tmp.path().join("repo-a/.decapod/workspaces/wt-a");
    fs::create_dir_all(&wt_a).unwrap();

    let make_record = |project_id: &str, repository: Option<&str>| CloudCustodyRecord {
        version: 1,
        origin: "https://service.example".into(),
        project_id: project_id.into(),
        repository: repository.map(str::to_string),
        task_id: "todo_uuid_1".into(),
        task_title: "UUID-routed task".into(),
        native_task_version: 2,
        workspace_id: "ws_uuid_a".into(),
        worktree_path: wt_a.clone(),
        branch: "agent/alice/todo_uuid_1".into(),
        actor: "alice".into(),
        custody_id: "custody_uuid_a".into(),
        pending_operation_id: None,
        pending_custody_id: None,
        pending_native_task_version: None,
        task_revision: Some(2),
        fencing_generation: Some(5),
        expires_at: None,
        invocation_id: Some("inv_a".into()),
        container_expected: false,
        container_runtime: None,
        container_name: None,
        container_id: None,
    };
    let make_task = |repo_id: &str| StorageTask {
        id: "todo_uuid_1".into(),
        hash: "todo_u".into(),
        title: "UUID-routed task".into(),
        description: None,
        status: "in_progress".into(),
        priority: "medium".into(),
        tags: vec![],
        assignee: Some("alice".into()),
        scope: "repo".into(),
        category: String::new(),
        dir_path: String::new(),
        repo_id: repo_id.into(),
        created_at: time::OffsetDateTime::now_utc(),
        updated_at: time::OffsetDateTime::now_utc(),
        version: 2,
    };
    let future = crate::core::time::format_rfc3339_nanos(
        time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    )
    .unwrap();
    let push_live = |transport: &MockCustodyTransport, project_id: &str| {
        transport.push_read(Ok(json!({
            "version": 1,
            "profile": "candidate-acceptance-v1",
            "status": "custody_current",
            "project_id": project_id,
            "task_id": "todo_uuid_1",
            "workspace_id": "ws_uuid_a",
            "custody_id": "custody_uuid_a",
            "task_revision": 2,
            "fencing_generation": 5,
            "authority_generation": 1,
            "expires_at": future,
        })));
    };

    // Positive control: Repo A routed to Project A with matching record + hosted task succeeds.
    let transport = MockCustodyTransport::new();
    push_live(&transport, PROJ_A);
    let rec_a = make_record(PROJ_A, Some("DecapodLabs/darkmatter"));
    let task_a = make_task(PROJ_A);
    verify_live_cloud_authoring_binding(
        &repo_a,
        &routed_a,
        &rec_a,
        2,
        5,
        "alice",
        &transport,
        Some(&task_a),
    )
    .expect("matching UUID-routed custody must succeed");

    // Attack 1: Project B custody record (with Repo B) presented for Repo A must fail before live call.
    let transport_1 = MockCustodyTransport::new();
    let rec_b_repo_b = make_record(PROJ_B, Some("DecapodLabs/other-repo"));
    let err1 = verify_live_cloud_authoring_binding(
        &repo_a,
        &routed_a,
        &rec_b_repo_b,
        2,
        5,
        "alice",
        &transport_1,
        Some(&task_a),
    )
    .unwrap_err();
    assert!(
        err1.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err1={err1}"
    );
    assert_eq!(transport_1.reads.borrow().len(), 0);

    // Attack 2: Forged custody record claiming Repo A + Project B (valid UUID pair) must fail
    // against Repo A's live route (Project A).
    let transport_2 = MockCustodyTransport::new();
    let rec_b_forged_repo_a = make_record(PROJ_B, Some("DecapodLabs/darkmatter"));
    let err2 = verify_live_cloud_authoring_binding(
        &repo_a,
        &routed_a,
        &rec_b_forged_repo_a,
        2,
        5,
        "alice",
        &transport_2,
        Some(&task_a),
    )
    .unwrap_err();
    assert!(
        err2.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err2={err2}"
    );
    assert_eq!(transport_2.reads.borrow().len(), 0);

    // Attack 3: Record bound to Project A, but hosted task belongs to Project B -> fail closed.
    let transport_3 = MockCustodyTransport::new();
    push_live(&transport_3, PROJ_A);
    let task_b = make_task(PROJ_B);
    let err3 = verify_live_cloud_authoring_binding(
        &repo_a,
        &routed_a,
        &rec_a,
        2,
        5,
        "alice",
        &transport_3,
        Some(&task_b),
    )
    .unwrap_err();
    assert!(
        err3.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err3={err3}"
    );

    // Attack 4: Record bound to Project A, but hosted task has empty repo_id -> fail closed for UUID-routed project.
    let transport_4 = MockCustodyTransport::new();
    push_live(&transport_4, PROJ_A);
    let task_empty = make_task("");
    let err4 = verify_live_cloud_authoring_binding(
        &repo_a,
        &routed_a,
        &rec_a,
        2,
        5,
        "alice",
        &transport_4,
        Some(&task_empty),
    )
    .unwrap_err();
    assert!(
        err4.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err4={err4}"
    );
}

#[test]
fn two_distinct_uuid_routed_projects_cannot_exchange_container_relay_authority() {
    use crate::core::container_signer::{ContainerSignerPolicy, WorkspaceCredentialsConfig};

    const PROJ_A: &str =
        "11111111-1111-4111-8111-111111111111/22222222-2222-4222-8222-222222222222";
    const PROJ_B: &str =
        "33333333-3333-4333-8333-333333333333/44444444-4444-4444-8444-444444444444";

    let repo_a = RepositoryIdentity {
        canonical_name: "DecapodLabs/darkmatter".into(),
        owner: "DecapodLabs".into(),
        repository: "darkmatter".into(),
        remote_url: "https://github.com/DecapodLabs/darkmatter.git".into(),
    };

    let tmp = tempdir().unwrap();
    let wt_a = tmp.path().join("wt-a");
    let wt_b = tmp.path().join("wt-b");
    fs::create_dir_all(&wt_a).unwrap();
    fs::create_dir_all(&wt_b).unwrap();
    let sock_a = tmp.path().join("relay-a.sock");
    let sock_b = tmp.path().join("relay-b.sock");

    let exec_a = Arc::new(MockRelayExecutor {
        calls: Mutex::new(Vec::new()),
    });
    let exec_b = Arc::new(MockRelayExecutor {
        calls: Mutex::new(Vec::new()),
    });

    let handler_a = Arc::new(HostCloudRelayHandler {
        project_id: PROJ_A.into(),
        repository: Some("DecapodLabs/darkmatter".into()),
        workspace_id: "ws_a".into(),
        worktree_path: wt_a,
        task_id: "todo_a".into(),
        custody_id: "custody_a".into(),
        invocation_id: "inv_a".into(),
        admission: None,
        executor: exec_a.clone(),
    });
    let handler_b = Arc::new(HostCloudRelayHandler {
        project_id: PROJ_B.into(),
        repository: Some("DecapodLabs/other-repo".into()),
        workspace_id: "ws_b".into(),
        worktree_path: wt_b,
        task_id: "todo_b".into(),
        custody_id: "custody_b".into(),
        invocation_id: "inv_b".into(),
        admission: None,
        executor: exec_b.clone(),
    });
    let dummy_policy = |repo: &str| ContainerSignerPolicy {
        allowed_repository: repo.into(),
        allowed_origin: "https://service.example".into(),
        allowed_agent_id: "alice".into(),
        credentials: WorkspaceCredentialsConfig::default(),
        session_expires_at: 0,
        revoked: Arc::new(AtomicBool::new(false)),
        device_key_store: None,
        access_token_digest: None,
    };
    let _srv_a =
        HostContainerSignerServer::bind_with_relay(&sock_a, dummy_policy(PROJ_A), Some(handler_a))
            .expect("bind relay server A");
    let _srv_b =
        HostContainerSignerServer::bind_with_relay(&sock_b, dummy_policy(PROJ_B), Some(handler_b))
            .expect("bind relay server B");

    // Positive control: Repo A + Project A relay bound to Repo A + socket A succeeds.
    let relay_a = RelayProofControlTransport::new(
        sock_a.clone(),
        "inv_a".into(),
        "ws_a".into(),
        PROJ_A.into(),
        "todo_a".into(),
        "custody_a".into(),
    )
    .with_repository("DecapodLabs/darkmatter");
    verify_container_relay_authoring(&repo_a, relay_a, 2, 7)
        .expect("matching UUID-routed container relay must succeed");
    assert_eq!(exec_a.calls.lock().unwrap().len(), 1);
    assert_eq!(exec_b.calls.lock().unwrap().len(), 0);

    // Attack 1: Project B relay handoff (repository=Repo B) presented in Repo A -> rejected before socket call.
    let relay_b_repo_b = RelayProofControlTransport::new(
        sock_b.clone(),
        "inv_b".into(),
        "ws_b".into(),
        PROJ_B.into(),
        "todo_b".into(),
        "custody_b".into(),
    )
    .with_repository("DecapodLabs/other-repo");
    let err1 = verify_container_relay_authoring(&repo_a, relay_b_repo_b, 2, 7).unwrap_err();
    assert!(
        err1.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err1={err1}"
    );
    assert_eq!(exec_b.calls.lock().unwrap().len(), 0);

    // Attack 2: Project B relay handoff with DECAPOD_CLOUD_REPOSITORY forged to Repo A ->
    // host relay server B rejects `request.repository != self.repository` with 0 executor calls.
    let relay_b_forged_repo_a = RelayProofControlTransport::new(
        sock_b.clone(),
        "inv_b".into(),
        "ws_b".into(),
        PROJ_B.into(),
        "todo_b".into(),
        "custody_b".into(),
    )
    .with_repository("DecapodLabs/darkmatter");
    let err2 = verify_container_relay_authoring(&repo_a, relay_b_forged_repo_a, 2, 7).unwrap_err();
    assert!(
        err2.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH")
            || err2.to_string().contains("CLOUD_ENTITLEMENT_DENIED"),
        "err2={err2}"
    );
    assert_eq!(exec_b.calls.lock().unwrap().len(), 0);

    // Attack 3: Project B relay handoff with DECAPOD_CLOUD_REPOSITORY omitted (wildcard UUID attempt) ->
    // rejected locally before hitting socket B.
    let relay_b_no_repo = RelayProofControlTransport::new(
        sock_b.clone(),
        "inv_b".into(),
        "ws_b".into(),
        PROJ_B.into(),
        "todo_b".into(),
        "custody_b".into(),
    );
    let err3 = verify_container_relay_authoring(&repo_a, relay_b_no_repo, 2, 7).unwrap_err();
    assert!(
        err3.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH"),
        "err3={err3}"
    );
    assert_eq!(exec_b.calls.lock().unwrap().len(), 0);

    // Attack 4: Forged transport sending Project A + Repo A to Project B's socket ->
    // host relay server B rejects `request.project_id != self.project_id` with 0 executor calls.
    let relay_a_to_sock_b = RelayProofControlTransport::new(
        sock_b.clone(),
        "inv_b".into(),
        "ws_b".into(),
        PROJ_A.into(),
        "todo_b".into(),
        "custody_b".into(),
    )
    .with_repository("DecapodLabs/darkmatter");
    let err4 = verify_container_relay_authoring(&repo_a, relay_a_to_sock_b, 2, 7).unwrap_err();
    assert!(
        err4.to_string().contains("CLOUD_CUSTODY_PROJECT_MISMATCH")
            || err4.to_string().contains("CLOUD_ENTITLEMENT_DENIED"),
        "err4={err4}"
    );
    assert_eq!(exec_b.calls.lock().unwrap().len(), 0);
}

#[test]
fn two_distinct_uuid_routed_projects_cannot_exchange_device_signer_scope() {
    use crate::core::cloud_dpop::{DeviceKeyStore, verify_dpop_proof};
    use crate::core::container_signer::{
        ContainerSignRequest, ContainerSignerPolicy, SignerCapabilityKind,
        WorkspaceCredentialsConfig, request_signature_via_socket,
    };

    const ORIGIN: &str = "https://service.example";
    const PROJ_A: &str =
        "11111111-1111-4111-8111-111111111111/22222222-2222-4222-8222-222222222222";
    const PROJ_B: &str =
        "33333333-3333-4333-8333-333333333333/44444444-4444-4444-8444-444444444444";

    let tmp = tempdir().unwrap();
    let repo_root = tmp.path().join("repo-a");
    let keys_dir = tmp.path().join("device-keys");
    fs::create_dir_all(&repo_root).unwrap();
    fs::create_dir_all(&keys_dir).unwrap();

    let store_a = DeviceKeyStore::with_root_dir(ORIGIN, PROJ_A, &repo_root, &keys_dir).unwrap();
    let store_b = DeviceKeyStore::with_root_dir(ORIGIN, PROJ_B, &repo_root, &keys_dir).unwrap();
    let key_a = store_a.load_or_create().expect("create key A");
    let key_b = store_b.load_or_create().expect("create key B");
    assert_ne!(
        key_a.jkt, key_b.jkt,
        "distinct UUID projects must have distinct keys"
    );
    assert_ne!(store_a.file_path(), store_b.file_path());
    assert_eq!(store_a.load().unwrap().unwrap().jkt, key_a.jkt);
    assert_eq!(store_b.load().unwrap().unwrap().jkt, key_b.jkt);

    let sock_a = tmp.path().join("signer-a.sock");
    let policy_a = ContainerSignerPolicy {
        allowed_repository: PROJ_A.into(),
        allowed_origin: ORIGIN.into(),
        allowed_agent_id: "alice".into(),
        credentials: WorkspaceCredentialsConfig {
            git_transport: None,
            github_api: None,
            propodus_cloud: Some("signer-broker".into()),
        },
        session_expires_at: 0,
        revoked: Arc::new(AtomicBool::new(false)),
        device_key_store: Some(store_a.clone()),
        access_token_digest: None,
    };
    let _srv_a = HostContainerSignerServer::bind(&sock_a, policy_a).expect("bind signer A");
    let url = format!("{ORIGIN}/functions/v1/decapod-onboarding/cloud-query");

    // Authorized signing request for Project A succeeds and signs strictly with key A.
    let ok_resp = request_signature_via_socket(
        &sock_a,
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: PROJ_A.into(),
            agent_id: "alice".into(),
            method: "POST".into(),
            url: url.clone(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
        },
    )
    .expect("socket call succeeds");
    assert!(
        ok_resp.ok,
        "expected Project A signing to pass: {ok_resp:?}"
    );
    assert_eq!(ok_resp.jkt.as_deref(), Some(key_a.jkt.as_str()));
    let proof = ok_resp.dpop_proof.expect("dpop proof");
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let verified = verify_dpop_proof(&proof, "POST", &url, None, None, None, now)
        .expect("DPoP proof must verify cryptographically");
    assert_eq!(verified.jkt, key_a.jkt);
    assert_ne!(verified.jkt, key_b.jkt);

    // Cross-project signing request for Project B (valid UUID pair!) on Project A's broker MUST fail.
    let cross_uuid_resp = request_signature_via_socket(
        &sock_a,
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: PROJ_B.into(),
            agent_id: "alice".into(),
            method: "POST".into(),
            url: url.clone(),
            nonce: None,
            aud: None,
            access_token_sha256: None,
        },
    )
    .expect("socket call returns structured denial");
    assert!(!cross_uuid_resp.ok);
    assert_eq!(
        cross_uuid_resp.code.as_deref(),
        Some("CONTAINER_SIGNER_WRONG_REPOSITORY")
    );
    assert!(cross_uuid_resp.dpop_proof.is_none());

    // Unrouted slug request against UUID-bound broker MUST also fail.
    let slug_resp = request_signature_via_socket(
        &sock_a,
        &ContainerSignRequest {
            capability: SignerCapabilityKind::PropodusCloud,
            repository: "DecapodLabs/darkmatter".into(),
            agent_id: "alice".into(),
            method: "POST".into(),
            url,
            nonce: None,
            aud: None,
            access_token_sha256: None,
        },
    )
    .expect("socket call returns structured denial");
    assert!(!slug_resp.ok);
    assert_eq!(
        slug_resp.code.as_deref(),
        Some("CONTAINER_SIGNER_WRONG_REPOSITORY")
    );

    // Deleting Project A's key must return None for Project A without falling back to Project B's key.
    store_a.delete().expect("delete key A");
    assert!(store_a.load().unwrap().is_none());
    assert_eq!(store_b.load().unwrap().unwrap().jkt, key_b.jkt);
}
