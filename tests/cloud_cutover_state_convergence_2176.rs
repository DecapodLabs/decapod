use decapod::core::backend::BackendSelection;
use decapod::core::cloud_cutover_convergence::{
    BackendSelectorKind, BackendType, CheckoutTopology, CutoverDisposition, CutoverFailure,
    CutoverReplayTarget, CutoverTransitionAuthorization, ProvenanceEventReplay,
    ProvenanceTaskReplay, ReplayRecordOutcome, execute_authorized_local_to_cloud_replay,
    file_sha256_hex, probe_explicit_backend_selection, verify_backend_selection_continuity,
};
use decapod::core::cloud_workspace::resolve_cloud_config_root;
use decapod::core::dactyl::DactylBridge;
use decapod::core::todo;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Cutover Test",
            "-c",
            "user.email=cutover@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_config(repo: &Path, backend_selector: &str) {
    let decapod_dir = repo.join(".decapod");
    fs::create_dir_all(&decapod_dir).unwrap();
    let content =
        format!("[repo]\nproduct_name = \"cutover-test\"\nbackend = \"{backend_selector}\"\n");
    fs::write(decapod_dir.join("config.toml"), content).unwrap();
}

fn init_git_repo(dir: &Path, backend_selector: &str, remote_url: &str) -> String {
    fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "--quiet", "-b", "master"]);
    git(dir, &["remote", "add", "origin", remote_url]);
    write_config(dir, backend_selector);
    fs::write(dir.join("README.md"), "# Cutover Test\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "--quiet", "-m", "initial commit"]);
    git(dir, &["rev-parse", "HEAD"])
}

#[derive(Default)]
struct InMemoryCloudReplayTarget {
    available: AtomicBool,
    fail_after_n_imports: AtomicUsize,
    imports_attempted: AtomicUsize,
    tasks: Mutex<BTreeMap<String, ProvenanceTaskReplay>>,
    events: Mutex<BTreeMap<String, ProvenanceEventReplay>>,
}

impl InMemoryCloudReplayTarget {
    fn new(available: bool) -> Self {
        Self {
            available: AtomicBool::new(available),
            fail_after_n_imports: AtomicUsize::new(usize::MAX),
            imports_attempted: AtomicUsize::new(0),
            tasks: Mutex::new(BTreeMap::new()),
            events: Mutex::new(BTreeMap::new()),
        }
    }

    fn set_available(&self, available: bool) {
        self.available.store(available, Ordering::SeqCst);
    }

    fn set_fail_after_n_imports(&self, limit: usize) {
        self.fail_after_n_imports.store(limit, Ordering::SeqCst);
    }

    fn task_count(&self) -> usize {
        self.tasks.lock().unwrap().len()
    }

    fn event_count(&self) -> usize {
        self.events.lock().unwrap().len()
    }
}

impl CutoverReplayTarget for InMemoryCloudReplayTarget {
    fn check_available(&self, repository: &str) -> Result<(), CutoverFailure> {
        if !self.available.load(Ordering::SeqCst) {
            return Err(CutoverFailure::backend_unavailable(
                "CLOUD_BACKEND_UNREACHABLE",
                format!("Cloud datastore for '{repository}' is currently unreachable."),
            ));
        }
        Ok(())
    }

    fn import_task(
        &self,
        record: &ProvenanceTaskReplay,
    ) -> Result<ReplayRecordOutcome, CutoverFailure> {
        if !self.available.load(Ordering::SeqCst) {
            return Err(CutoverFailure::backend_unavailable(
                "CLOUD_BACKEND_INTERRUPTED",
                "Cloud backend became unavailable during task replay.",
            ));
        }
        let mut tasks = self.tasks.lock().unwrap();
        if tasks.contains_key(&record.provenance.idempotency_key) {
            return Ok(ReplayRecordOutcome::AlreadyReconciled);
        }
        let n = self.imports_attempted.fetch_add(1, Ordering::SeqCst);
        if n >= self.fail_after_n_imports.load(Ordering::SeqCst) {
            return Err(CutoverFailure::backend_unavailable(
                "CLOUD_BACKEND_MID_REPLAY_OUTAGE",
                "Transient Cloud outage interrupted replay mid-batch.",
            ));
        }
        tasks.insert(record.provenance.idempotency_key.clone(), record.clone());
        Ok(ReplayRecordOutcome::Imported)
    }

    fn import_event(
        &self,
        record: &ProvenanceEventReplay,
    ) -> Result<ReplayRecordOutcome, CutoverFailure> {
        if !self.available.load(Ordering::SeqCst) {
            return Err(CutoverFailure::backend_unavailable(
                "CLOUD_BACKEND_INTERRUPTED",
                "Cloud backend became unavailable during event replay.",
            ));
        }
        let mut events = self.events.lock().unwrap();
        if events.contains_key(&record.provenance.idempotency_key) {
            return Ok(ReplayRecordOutcome::AlreadyReconciled);
        }
        let n = self.imports_attempted.fetch_add(1, Ordering::SeqCst);
        if n >= self.fail_after_n_imports.load(Ordering::SeqCst) {
            return Err(CutoverFailure::backend_unavailable(
                "CLOUD_BACKEND_MID_REPLAY_OUTAGE",
                "Transient Cloud outage interrupted replay mid-batch.",
            ));
        }
        events.insert(record.provenance.idempotency_key.clone(), record.clone());
        Ok(ReplayRecordOutcome::Imported)
    }
}

#[test]
fn explicit_backend_selection_survives_accepted_worktree_clone_resumed_and_fresh_session() {
    let tmp = TempDir::new().unwrap();
    let remote = "https://github.com/DecapodLabs/cutover-convergence.git";

    // 1. Canonical selector (`darkmatter`) survives accepted root, linked worktree,
    //    standalone clone, resumed runtime, and fresh session.
    let canonical_repo = tmp.path().join("canonical-darkmatter");
    init_git_repo(&canonical_repo, "darkmatter", remote);

    let wt_canonical = tmp.path().join("wt-canonical");
    git(
        &canonical_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/canonical",
            wt_canonical.to_str().unwrap(),
        ],
    );

    let clone_canonical = tmp.path().join("clone-canonical");
    git(
        tmp.path(),
        &[
            "clone",
            "--quiet",
            canonical_repo.to_str().unwrap(),
            clone_canonical.to_str().unwrap(),
        ],
    );
    git(&clone_canonical, &["remote", "set-url", "origin", remote]);

    let probe_accepted = probe_explicit_backend_selection(&canonical_repo, None).unwrap();
    let probe_worktree =
        probe_explicit_backend_selection(&wt_canonical, Some(&canonical_repo)).unwrap();
    let probe_clone =
        probe_explicit_backend_selection(&clone_canonical, Some(&canonical_repo)).unwrap();
    let probe_resumed =
        probe_explicit_backend_selection(&wt_canonical, Some(&canonical_repo)).unwrap();

    assert_eq!(
        probe_accepted.selector_kind,
        BackendSelectorKind::CanonicalDarkmatter
    );
    assert_eq!(probe_accepted.effective_backend, BackendType::Cloud);
    assert_eq!(probe_accepted.topology, CheckoutTopology::AcceptedRoot);
    assert_eq!(probe_worktree.topology, CheckoutTopology::LinkedWorktree);
    assert_eq!(probe_clone.topology, CheckoutTopology::StandaloneClone);
    assert_eq!(
        probe_accepted.repository.as_deref(),
        Some("DecapodLabs/cutover-convergence")
    );
    verify_backend_selection_continuity(&[
        probe_accepted.clone(),
        probe_worktree,
        probe_clone,
        probe_resumed,
    ])
    .expect("canonical darkmatter selection must survive across topologies and sessions");

    // 2. Supported legacy selector (`cloud`) survives identically.
    let legacy_repo = tmp.path().join("legacy-cloud");
    init_git_repo(&legacy_repo, "cloud", remote);
    let wt_legacy = tmp.path().join("wt-legacy");
    git(
        &legacy_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/legacy",
            wt_legacy.to_str().unwrap(),
        ],
    );
    let probe_legacy_root = probe_explicit_backend_selection(&legacy_repo, None).unwrap();
    let probe_legacy_wt = probe_explicit_backend_selection(&wt_legacy, Some(&legacy_repo)).unwrap();
    assert_eq!(
        probe_legacy_root.selector_kind,
        BackendSelectorKind::LegacyCloud
    );
    assert_eq!(probe_legacy_root.effective_backend, BackendType::Cloud);
    assert_eq!(
        probe_legacy_wt.selector_kind,
        BackendSelectorKind::LegacyCloud
    );
    assert_eq!(probe_legacy_wt.effective_backend, BackendType::Cloud);
    verify_backend_selection_continuity(&[probe_legacy_root, probe_legacy_wt]).unwrap();

    // 3. Governed Local-to-Cloud cutover worktree resolves Cloud config root on the
    //    worktree while ordinary Local stays strictly Local and refuses remote routes.
    let local_repo = tmp.path().join("ordinary-local");
    init_git_repo(&local_repo, "local", remote);
    let wt_ordinary_local = tmp.path().join("wt-ordinary-local");
    git(
        &local_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/stay-local",
            wt_ordinary_local.to_str().unwrap(),
        ],
    );
    let probe_local_root = probe_explicit_backend_selection(&local_repo, None).unwrap();
    let probe_local_wt =
        probe_explicit_backend_selection(&wt_ordinary_local, Some(&local_repo)).unwrap();
    assert_eq!(probe_local_root.effective_backend, BackendType::Local);
    assert_eq!(probe_local_wt.effective_backend, BackendType::Local);
    assert!(!probe_local_wt.is_cutover_candidate);
    assert_eq!(
        resolve_cloud_config_root(&local_repo, &wt_ordinary_local),
        local_repo.as_path()
    );
    // Ordinary Local fails closed if passed a remote datastore URI.
    let local_selection = BackendSelection::from_project(&wt_ordinary_local).unwrap();
    let err = local_selection
        .route(Some("https://api.decapod.example/v1/datastore"))
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("local backend must not receive a remote datastore route"),
        "unexpected local route error: {err}"
    );

    // Cutover worktree switches `.decapod/config.toml` to `darkmatter` while accepted root stays `local`.
    let wt_cutover = tmp.path().join("wt-cutover");
    git(
        &local_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/cutover-cloud",
            wt_cutover.to_str().unwrap(),
        ],
    );
    write_config(&wt_cutover, "darkmatter");
    let probe_cutover = probe_explicit_backend_selection(&wt_cutover, Some(&local_repo)).unwrap();
    assert!(probe_cutover.is_cutover_candidate);
    assert_eq!(probe_cutover.effective_backend, BackendType::Cloud);
    assert_eq!(
        resolve_cloud_config_root(&local_repo, &wt_cutover),
        wt_cutover.as_path()
    );

    // Continuity verifier explicitly rejects silent backend drift between Cloud and Local.
    let drift_err =
        verify_backend_selection_continuity(&[probe_accepted, probe_local_wt]).unwrap_err();
    assert_eq!(
        drift_err.disposition,
        CutoverDisposition::TransitionUnauthorized
    );
    assert_eq!(drift_err.code.as_ref(), "CUTOVER_BACKEND_DRIFT_DETECTED");
}

#[test]
fn authorized_local_to_cloud_replay_is_provenance_bound_idempotent_and_preserves_sqlite() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("local-repo");
    let remote = "https://github.com/DecapodLabs/cutover-replay.git";
    let head_sha = init_git_repo(&repo, "local", remote);

    // Populate a real Local Decapod SQLite datastore via canonical `todo` APIs.
    let data_root = repo.join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
    todo::initialize_todo_db(&data_root).unwrap();

    let added_1 = todo::add_task(
        &data_root,
        &todo::TodoCommand::Add {
            title: "Preserve historical task 1".to_string(),
            description: "Created before Local -> Cloud cutover".to_string(),
            priority: "high".to_string(),
            tags: "cloud,cutover".to_string(),
            owner: "agent-local".to_string(),
            due: None,
            r#ref: String::new(),
            scope: "root".to_string(),
            dir: Some(repo.to_string_lossy().to_string()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task1_id = added_1["id"].as_str().unwrap().to_string();

    let added_2 = todo::add_task(
        &data_root,
        &todo::TodoCommand::Add {
            title: "Preserve historical task 2".to_string(),
            description: "Claimed before cutover".to_string(),
            priority: "medium".to_string(),
            tags: "cutover".to_string(),
            owner: "agent-local".to_string(),
            due: None,
            r#ref: String::new(),
            scope: "root".to_string(),
            dir: Some(repo.to_string_lossy().to_string()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .unwrap();
    let task2_id = added_2["id"].as_str().unwrap().to_string();

    let _ = todo::claim_task(
        &data_root,
        &task2_id,
        "agent-local",
        todo::ClaimMode::Exclusive,
    )
    .unwrap();

    let db_path = data_root.join("decapod.db");
    let initial_sha = file_sha256_hex(&db_path).unwrap();

    let auth = CutoverTransitionAuthorization {
        authorization_id: "auth-cutover-2176-001".to_string(),
        approved_by: "org-admin@decapod.example".to_string(),
        repository: "DecapodLabs/cutover-replay".to_string(),
        source_backend: BackendType::Local,
        target_backend: BackendType::Cloud,
        source_commit: head_sha.clone(),
        source_db_sha256: initial_sha.clone(),
        approved_at_epoch: 1_797_500_000,
        expires_at_epoch: Some(1_797_600_000),
        revoked: false,
    };

    // Simulate an interrupted mid-replay outage after 1 imported record, then recover.
    let target = InMemoryCloudReplayTarget::new(true);
    target.set_fail_after_n_imports(1);
    let interrupted =
        execute_authorized_local_to_cloud_replay(&db_path, &auth, 1_797_500_100, &target)
            .unwrap_err();
    assert_eq!(
        interrupted.disposition,
        CutoverDisposition::BackendUnavailable,
        "unexpected error: {interrupted:?}"
    );
    assert!(interrupted.retryable);
    assert_eq!(target.task_count(), 1);
    assert_eq!(file_sha256_hex(&db_path).unwrap(), initial_sha);

    // Recover backend and resume the exact same provenance-bound replay.
    target.set_fail_after_n_imports(usize::MAX);
    let resumed =
        execute_authorized_local_to_cloud_replay(&db_path, &auth, 1_797_500_200, &target).unwrap();
    assert_eq!(resumed.disposition, CutoverDisposition::CutoverConverged);
    assert!(resumed.source_db_preserved);
    assert_eq!(resumed.tasks_discovered, 2);
    assert_eq!(resumed.tasks_already_reconciled, 1);
    assert_eq!(resumed.tasks_imported, 1);
    assert!(resumed.events_discovered >= 3);
    assert_eq!(resumed.events_imported, resumed.events_discovered);
    assert_eq!(resumed.unsupported_records, 0);
    assert_eq!(resumed.fabricated_records, 0);
    assert_eq!(target.task_count(), 2);
    assert_eq!(target.event_count(), resumed.events_discovered);

    // Verify provenance binding on every replayed task.
    let stored_tasks = target.tasks.lock().unwrap();
    let ids: Vec<String> = stored_tasks.values().map(|r| r.task.id.clone()).collect();
    assert!(ids.contains(&task1_id));
    assert!(ids.contains(&task2_id));
    for rec in stored_tasks.values() {
        assert_eq!(rec.provenance.authorization_id, auth.authorization_id);
        assert_eq!(rec.provenance.approved_by, auth.approved_by);
        assert_eq!(rec.provenance.repository, auth.repository);
        assert_eq!(rec.provenance.source_commit, head_sha);
        assert_eq!(rec.provenance.source_db_sha256, initial_sha);
        assert_eq!(rec.provenance.idempotency_key.len(), 64);
    }
    drop(stored_tasks);

    // Full repeat replay is strictly idempotent: zero new imports, zero duplicates.
    let repeated =
        execute_authorized_local_to_cloud_replay(&db_path, &auth, 1_797_500_300, &target).unwrap();
    assert_eq!(repeated.disposition, CutoverDisposition::CutoverConverged);
    assert_eq!(repeated.tasks_imported, 0);
    assert_eq!(repeated.tasks_already_reconciled, 2);
    assert_eq!(repeated.events_imported, 0);
    assert_eq!(
        repeated.events_already_reconciled,
        repeated.events_discovered
    );
    assert_eq!(target.task_count(), 2);
    assert_eq!(target.event_count(), repeated.events_discovered);
    assert_eq!(file_sha256_hex(&db_path).unwrap(), initial_sha);
}

#[test]
fn fail_closed_distinguishes_unauthorized_unsupported_history_and_unavailable_backend() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("neg-repo");
    let head_sha = init_git_repo(
        &repo,
        "local",
        "https://github.com/DecapodLabs/cutover-neg.git",
    );
    let data_root = repo.join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
    todo::initialize_todo_db(&data_root).unwrap();
    let db_path = data_root.join("decapod.db");
    let db_sha = file_sha256_hex(&db_path).unwrap();

    let valid_auth = CutoverTransitionAuthorization {
        authorization_id: "auth-neg-2176".to_string(),
        approved_by: "admin@decapod.example".to_string(),
        repository: "DecapodLabs/cutover-neg".to_string(),
        source_backend: BackendType::Local,
        target_backend: BackendType::Cloud,
        source_commit: head_sha.clone(),
        source_db_sha256: db_sha.clone(),
        approved_at_epoch: 1_797_500_000,
        expires_at_epoch: Some(1_797_600_000),
        revoked: false,
    };

    let target = InMemoryCloudReplayTarget::new(true);

    // 1. Missing authorization_id refuses silent migration.
    let mut no_auth = valid_auth.clone();
    no_auth.authorization_id.clear();
    let err = execute_authorized_local_to_cloud_replay(&db_path, &no_auth, 1_797_500_010, &target)
        .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::TransitionUnauthorized);
    assert_eq!(err.code.as_ref(), "CUTOVER_AUTHORIZATION_REQUIRED");

    // 2. Revoked & expired authorizations fail closed.
    let mut revoked_auth = valid_auth.clone();
    revoked_auth.revoked = true;
    let err =
        execute_authorized_local_to_cloud_replay(&db_path, &revoked_auth, 1_797_500_010, &target)
            .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::TransitionUnauthorized);
    assert_eq!(err.code.as_ref(), "CUTOVER_AUTHORIZATION_REVOKED");

    let err =
        execute_authorized_local_to_cloud_replay(&db_path, &valid_auth, 1_797_600_001, &target)
            .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::TransitionUnauthorized);
    assert_eq!(err.code.as_ref(), "CUTOVER_AUTHORIZATION_EXPIRED");

    // 3. Unavailable Cloud backend is explicitly distinct from CutoverConverged and UnsupportedHistory.
    target.set_available(false);
    let err =
        execute_authorized_local_to_cloud_replay(&db_path, &valid_auth, 1_797_500_010, &target)
            .unwrap_err();
    assert_eq!(
        err.disposition,
        CutoverDisposition::BackendUnavailable,
        "unexpected error: {err:?}"
    );
    assert!(err.retryable);
    assert_eq!(target.task_count(), 0);
    target.set_available(true);

    // 4. Digest mismatch (drifted snapshot after approval) -> UnsupportedHistory.
    let mut drifted_auth = valid_auth.clone();
    drifted_auth.source_db_sha256 = "0".repeat(64);
    let err =
        execute_authorized_local_to_cloud_replay(&db_path, &drifted_auth, 1_797_500_010, &target)
            .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::UnsupportedHistory);
    assert_eq!(err.code.as_ref(), "CUTOVER_SOURCE_DB_DIGEST_MISMATCH");

    // 5. Corrupt non-SQLite file -> UnsupportedHistory (no fabricated state).
    let corrupt_db = tmp.path().join("corrupt.db");
    fs::write(&corrupt_db, b"not a valid sqlite database file").unwrap();
    let mut corrupt_auth = valid_auth.clone();
    corrupt_auth.source_db_sha256 = file_sha256_hex(&corrupt_db).unwrap();
    let err = execute_authorized_local_to_cloud_replay(
        &corrupt_db,
        &corrupt_auth,
        1_797_500_010,
        &target,
    )
    .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::UnsupportedHistory);

    // 6. Unsupported event stream in historical SQLite -> UnsupportedHistory (never silently dropped).
    {
        let rw =
            DactylBridge::open_local(&db_path, memoria_core::data_handler::AccessMode::ReadWrite)
                .unwrap();
        rw.write(
            "INSERT INTO events (event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            &[
                "evt-unsupported-stream".into(),
                "2026-12-17T00:00:00Z".into(),
                999i64.into(),
                "unknown_legacy_v0".into(),
                "legacy".into(),
                "subj-1".into(),
                "legacy.op".into(),
                "{}".into(),
                "legacy-actor".into(),
            ],
        )
        .unwrap();
    }
    let mut unsupported_stream_auth = valid_auth.clone();
    unsupported_stream_auth.source_db_sha256 = file_sha256_hex(&db_path).unwrap();
    let err = execute_authorized_local_to_cloud_replay(
        &db_path,
        &unsupported_stream_auth,
        1_797_500_010,
        &target,
    )
    .unwrap_err();
    assert_eq!(err.disposition, CutoverDisposition::UnsupportedHistory);
    assert_eq!(err.code.as_ref(), "CUTOVER_UNSUPPORTED_EVENT_STREAM");
    assert_eq!(target.task_count(), 0);
    assert_eq!(target.event_count(), 0);
}
