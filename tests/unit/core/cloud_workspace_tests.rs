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
    assert!(cmd.contains("DECAPOD_CLOUD_TASK_ID=feat_123"));
    assert!(cmd.contains("DECAPOD_CLOUD_CUSTODY_ID=custody_123"));
    assert!(cmd.contains("DECAPOD_CLOUD_INVOCATION_ID=inv_123"));
    assert!(!cmd.contains("DECAPOD_LOCAL_ONLY=1"));
    assert!(!cmd.contains("decapod.db"));
    assert!(!cmd.contains("database backup"));
}

fn write_test_config(root: &Path, backend: &str) {
    fs::create_dir_all(root.join(".decapod")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        format!(
            "schema_version = \"1.0.0\"\n\n[repo]\nproduct_name = \"cutover-test\"\nbase_branch = \"master\"\nbackend = \"{backend}\"\n"
        ),
    )
    .unwrap();
}

#[test]
fn resolve_cloud_config_root_prefers_cutover_worktree_and_keeps_local_fail_closed() {
    let tmp = tempdir().unwrap();
    let main_root = tmp.path().join("repo");
    let cutover_wt = main_root.join(".decapod/workspaces/wt-cloud-cutover");
    let local_wt = main_root.join(".decapod/workspaces/wt-local");

    fs::create_dir_all(&main_root).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "master"])
            .current_dir(&main_root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/example/cutover-unit.git",
            ])
            .current_dir(&main_root)
            .status()
            .unwrap()
            .success()
    );
    write_test_config(&main_root, "local");
    write_test_config(&cutover_wt, "cloud");
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "agent/a/cutover"])
            .current_dir(&cutover_wt)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args([
                "remote",
                "add",
                "origin",
                "https://github.com/example/cutover-unit.git",
            ])
            .current_dir(&cutover_wt)
            .status()
            .unwrap()
            .success()
    );
    write_test_config(&local_wt, "local");

    assert_eq!(
        resolve_cloud_config_root(&main_root, &cutover_wt),
        cutover_wt.as_path()
    );
    assert_eq!(
        resolve_cloud_config_root(&main_root, &local_wt),
        main_root.as_path()
    );

    let cloud_sel = BackendSelection::from_project(&cutover_wt).expect("cloud cutover selection");
    let cloud_route = cloud_sel
        .route(Some("https://service.example"))
        .expect("cutover worktree routes to cloud");
    assert_eq!(cloud_route.cloud_uri(), Some("https://service.example"));

    let local_sel = BackendSelection::from_project(&main_root).expect("local root selection");
    let err = local_sel
        .route(Some("https://service.example"))
        .expect_err("non-cutover local repo must reject remote datastore route");
    assert!(
        err.to_string()
            .contains("local backend must not receive a remote datastore route"),
        "unexpected error: {err}"
    );
}

#[test]
fn committed_ref_is_cloud_project_detects_cloud_and_local_branches() {
    let tmp = tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(status.success(), "git {:?} failed", args);
    };
    git(&["init", "-q", "-b", "master"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.com"]);
    write_test_config(&repo, "local");
    git(&["add", ".decapod/config.toml"]);
    git(&["commit", "-q", "-m", "init local"]);

    git(&["checkout", "-q", "-b", "feat/cloud-base"]);
    write_test_config(&repo, "cloud");
    git(&["add", ".decapod/config.toml"]);
    git(&["commit", "-q", "-m", "switch to cloud"]);
    git(&["checkout", "-q", "master"]);

    assert!(!committed_ref_is_cloud_project(&repo, "master"));
    assert!(committed_ref_is_cloud_project(&repo, "feat/cloud-base"));
    assert!(!committed_ref_is_cloud_project(&repo, "nonexistent-ref"));
}

#[test]
fn custody_reconcile_and_live_check_distinguish_native_task_version_from_task_revision() {
    struct EchoFenceTransport {
        writes: RefCell<Vec<(String, JsonValue)>>,
        reads: RefCell<Vec<(String, JsonValue)>>,
        task_revision: i64,
        fencing_generation: i64,
        expires_at: String,
    }

    impl ProofControlTransport for EchoFenceTransport {
        fn write_control(
            &self,
            op_name: &str,
            payload: &JsonValue,
        ) -> Result<JsonValue, CloudControlError> {
            self.writes
                .borrow_mut()
                .push((op_name.to_string(), payload.clone()));
            Ok(json!({
                "version": 1,
                "profile": "candidate-acceptance-v1",
                "status": "custody_bound",
                "operation_id": payload["operation_id"],
                "project_id": payload["project_id"],
                "task_id": payload["task_id"],
                "workspace_id": payload["workspace_id"],
                "custody_id": payload["custody_id"],
                "task_revision": self.task_revision,
                "fencing_generation": self.fencing_generation,
                "authority_generation": 1,
                "expires_at": self.expires_at,
            }))
        }

        fn read_control(
            &self,
            op_name: &str,
            payload: &JsonValue,
        ) -> Result<JsonValue, CloudControlError> {
            self.reads
                .borrow_mut()
                .push((op_name.to_string(), payload.clone()));
            Ok(json!({
                "version": 1,
                "profile": "candidate-acceptance-v1",
                "status": "custody_current",
                "project_id": payload["project_id"],
                "task_id": payload["task_id"],
                "workspace_id": payload["workspace_id"],
                "custody_id": payload["custody_id"],
                "task_revision": self.task_revision,
                "fencing_generation": self.fencing_generation,
                "authority_generation": 1,
                "expires_at": self.expires_at,
            }))
        }
    }

    let tmp = tempdir().unwrap();
    let main_root = tmp.path().join("repo");
    let wt = main_root.join(".decapod/workspaces/agent-w2-feat_01claim");
    fs::create_dir_all(&wt).unwrap();
    let store = CloudCustodyStore::at(tmp.path().join("custody"));

    let future = crate::core::time::format_rfc3339_nanos(
        time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    )
    .unwrap();
    let transport = EchoFenceTransport {
        writes: RefCell::new(Vec::new()),
        reads: RefCell::new(Vec::new()),
        task_revision: 1,
        fencing_generation: 1,
        expires_at: future,
    };

    // Real hosted post-claim state: `todo add` starts at (version=1, revision=1),
    // `todo claim` increments `version` to 2 while `task_revision` stays 1.
    let mut params = CloudCustodyBindParams {
        origin: "https://service.example".into(),
        project_id: "DecapodLabs/dactyl".into(),
        task_id: "feat_01claim".into(),
        task_title: "Claimed hosted task".into(),
        native_task_version: 2,
        workspace_id: "ws_claim_1".into(),
        worktree_path: wt.clone(),
        branch: "agent/w2/feat_01claim-work".into(),
        actor: "agy-w2".into(),
        ttl_seconds: 600,
        invocation_id: Some("inv_claim_1".into()),
        container_expected: false,
    };

    // Step 1: Initial bind succeeds with task_revision=1 while native_task_version=2.
    let (record, receipt) = custody_bind_or_reconcile(&transport, &store, &main_root, &params)
        .expect("initial custody bind must succeed when native_task_version=2, task_revision=1");
    assert_eq!(record.native_task_version, 2);
    assert_eq!(record.task_revision, Some(1));
    assert_eq!(receipt.task_revision, 1);
    assert_eq!(receipt.fencing_generation, 1);

    // Step 2: Idempotent Case-2 re-ensure must NOT fail with false CLOUD_CUSTODY_DRIFT
    // even though task_revision (1) != native_task_version (2).
    let (rebound, live_receipt) =
        custody_bind_or_reconcile(&transport, &store, &main_root, &params)
            .expect("Case-2 re-ensure must succeed when native_task_version=2 and task_revision=1");
    assert_eq!(rebound.native_task_version, 2);
    assert_eq!(rebound.task_revision, Some(1));
    assert_eq!(live_receipt.task_revision, 1);
    assert_eq!(transport.writes.borrow().len(), 1);
    assert_eq!(transport.reads.borrow().len(), 2);
    assert_eq!(transport.reads.borrow()[1].1["task_revision"], 1);

    // Step 3: Real native_task_version drift (2 -> 3) MUST still fail closed with CLOUD_CUSTODY_DRIFT.
    params.native_task_version = 3;
    let drift_err = custody_bind_or_reconcile(&transport, &store, &main_root, &params)
        .expect_err("real native_task_version drift must fail closed");
    assert!(
        drift_err.to_string().contains("CLOUD_CUSTODY_DRIFT"),
        "expected CLOUD_CUSTODY_DRIFT, got: {drift_err}"
    );
    assert!(
        drift_err.to_string().contains("native_task_version 2"),
        "expected native_task_version context in error, got: {drift_err}"
    );

    // Step 4: Live hosted-task verification succeeds when hosted.version == native_task_version (2)
    // and task_revision == 1, and fails closed on version/status/actor drift.
    validate_hosted_task_custody_match(
        "feat_01claim",
        2,
        1,
        "agy-w2",
        2,
        "in_progress",
        Some("agy-w2"),
    )
    .expect("live custody match must succeed when hosted.version == native_task_version (2) and revision == 1");

    let live_drift = validate_hosted_task_custody_match(
        "feat_01claim",
        2,
        1,
        "agy-w2",
        3,
        "in_progress",
        Some("agy-w2"),
    )
    .expect_err("live custody match must fail closed when hosted.version drifts to 3");
    assert!(
        live_drift.to_string().contains("CLOUD_CUSTODY_DRIFT")
            && live_drift.to_string().contains("native_task_version=2")
            && live_drift.to_string().contains("revision=1"),
        "unexpected live drift error: {live_drift}"
    );
}

#[test]
fn routed_uuid_project_matches_checkout_identity_while_foreign_slug_and_rebind_fail_closed() {
    let checkout_slug = "example/cloud-repo";
    let routed_uuid = "00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000002";
    let other_uuid = "00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000099";

    assert!(cloud_project_matches_checkout_identity(
        checkout_slug,
        checkout_slug
    ));
    assert!(cloud_project_matches_checkout_identity(
        routed_uuid,
        checkout_slug
    ));
    assert!(!cloud_project_matches_checkout_identity("", checkout_slug));
    assert!(!cloud_project_matches_checkout_identity(
        "other-org/other-repo",
        checkout_slug
    ));
    assert!(!cloud_project_matches_checkout_identity(
        "not-a-uuid/00000000-0000-4000-8000-000000000002",
        checkout_slug
    ));
    assert!(!cloud_project_matches_checkout_identity(
        "00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000002/extra",
        checkout_slug
    ));

    // Binding custody under a routed <org_uuid>/<repo_uuid> succeeds, and attempting
    // to rebind the same worktree under a different routed UUID still fails closed.
    struct EchoUuidTransport {
        expires_at: String,
    }
    impl ProofControlTransport for EchoUuidTransport {
        fn write_control(
            &self,
            _op_name: &str,
            payload: &JsonValue,
        ) -> Result<JsonValue, CloudControlError> {
            Ok(json!({
                "version": 1,
                "profile": "candidate-acceptance-v1",
                "status": "custody_bound",
                "operation_id": payload["operation_id"],
                "project_id": payload["project_id"],
                "task_id": payload["task_id"],
                "workspace_id": payload["workspace_id"],
                "custody_id": payload["custody_id"],
                "task_revision": 1,
                "fencing_generation": 1,
                "authority_generation": 1,
                "expires_at": self.expires_at,
            }))
        }

        fn read_control(
            &self,
            _op_name: &str,
            payload: &JsonValue,
        ) -> Result<JsonValue, CloudControlError> {
            Ok(json!({
                "version": 1,
                "profile": "candidate-acceptance-v1",
                "status": "custody_current",
                "project_id": payload["project_id"],
                "task_id": payload["task_id"],
                "workspace_id": payload["workspace_id"],
                "custody_id": payload["custody_id"],
                "task_revision": 1,
                "fencing_generation": 1,
                "authority_generation": 1,
                "expires_at": self.expires_at,
            }))
        }
    }

    let tmp = tempdir().unwrap();
    let main_root = tmp.path().join("repo");
    let wt = main_root.join(".decapod/workspaces/wt-routed-uuid");
    fs::create_dir_all(&wt).unwrap();
    let store = CloudCustodyStore::at(tmp.path().join("custody-store"));
    let future = crate::core::time::format_rfc3339_nanos(
        time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    )
    .unwrap();
    let transport = EchoUuidTransport { expires_at: future };
    let mut params = CloudCustodyBindParams {
        origin: "https://service.example".into(),
        project_id: routed_uuid.into(),
        task_id: "feat_01uuid".into(),
        task_title: "Routed UUID custody bind".into(),
        native_task_version: 2,
        workspace_id: "ws_uuid_1".into(),
        worktree_path: wt.clone(),
        branch: "agent/agy-w2/feat_01uuid-routed".into(),
        actor: "agy-w2".into(),
        ttl_seconds: 900,
        invocation_id: None,
        container_expected: false,
    };
    let (record, _) = custody_bind_or_reconcile(&transport, &store, &main_root, &params)
        .expect("routed UUID custody bind must succeed");
    assert_eq!(record.project_id, routed_uuid);

    params.project_id = other_uuid.into();
    let rebind_err = custody_bind_or_reconcile(&transport, &store, &main_root, &params)
        .expect_err("rebind against a different routed UUID must fail closed");
    assert!(
        rebind_err
            .to_string()
            .contains("CLOUD_CUSTODY_CHECKOUT_MISMATCH"),
        "unexpected rebind error: {rebind_err}"
    );
}
