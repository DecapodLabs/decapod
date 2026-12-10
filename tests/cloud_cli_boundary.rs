use anyhow::Result;
use async_trait::async_trait;
use clap::Parser;
use decapod::CloudRuntimeConfig;
use decapod::core::backend::{BackendRoute, StorageContext};
use decapod::core::dactyl_todo::DactylTodoStore;
use decapod::core::error::DecapodError;
use decapod::core::repo_identity::{RepositoryIdentity, resolve_repository_identity};
use decapod::core::storage::{Task, TodoStore};
use decapod::core::store::{Store, StoreKind};
use decapod::core::todo::{CloudTodoStoreFactory, TodoCli, run_todo_cli_with_cloud_factory};
use std::process::Command;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

#[derive(Clone, Default)]
struct MockPropodusStore {
    calls: Arc<Mutex<Vec<String>>>,
    tasks: Arc<Mutex<Vec<Task>>>,
}

impl MockPropodusStore {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls lock").clone()
    }
}

#[async_trait]
impl TodoStore for MockPropodusStore {
    async fn list_tasks(&self) -> Result<Vec<Task>> {
        self.calls.lock().expect("calls lock").push("list".into());
        Ok(self.tasks.lock().expect("tasks lock").clone())
    }

    async fn add_task(&self, mut task: Task, _actor: String, _intent: String) -> Result<Task> {
        self.calls.lock().expect("calls lock").push("add".into());
        task.id = "cloud-cli-1".into();
        self.tasks.lock().expect("tasks lock").push(task.clone());
        Ok(task)
    }

    async fn claim_task(&self, id: &str, _actor: String) -> Result<Task> {
        self.calls.lock().expect("calls lock").push("claim".into());
        let mut tasks = self.tasks.lock().expect("tasks lock");
        let task = tasks.iter_mut().find(|task| task.id == id).expect("task");
        task.assignee = Some("cli-agent".into());
        Ok(task.clone())
    }

    async fn complete_task(&self, id: &str, _actor: String, _resolution: String) -> Result<Task> {
        self.calls
            .lock()
            .expect("calls lock")
            .push("complete".into());
        let mut tasks = self.tasks.lock().expect("tasks lock");
        let task = tasks.iter_mut().find(|task| task.id == id).expect("task");
        task.status = "completed".into();
        Ok(task.clone())
    }
}

#[derive(Clone)]
struct MockFactory {
    store: MockPropodusStore,
    builds: Arc<Mutex<usize>>,
    identities: Arc<Mutex<Vec<String>>>,
}

impl CloudTodoStoreFactory for MockFactory {
    fn build(
        &self,
        config: &CloudRuntimeConfig,
        identity: &RepositoryIdentity,
    ) -> Result<Box<dyn TodoStore>, DecapodError> {
        assert_eq!(config.provider, "dactyl");
        *self.builds.lock().expect("builds lock") += 1;
        self.identities
            .lock()
            .expect("identities lock")
            .push(identity.canonical_name.clone());
        Ok(Box::new(self.store.clone()))
    }
}

struct FailingStore;

#[async_trait]
impl TodoStore for FailingStore {
    async fn list_tasks(&self) -> Result<Vec<Task>> {
        Err(anyhow::anyhow!("transport failure from fake Propodus"))
    }

    async fn add_task(&self, _task: Task, _actor: String, _intent: String) -> Result<Task> {
        Err(anyhow::anyhow!("transport failure from fake Propodus"))
    }

    async fn claim_task(&self, _id: &str, _actor: String) -> Result<Task> {
        Err(anyhow::anyhow!("transport failure from fake Propodus"))
    }

    async fn complete_task(&self, _id: &str, _actor: String, _resolution: String) -> Result<Task> {
        Err(anyhow::anyhow!("transport failure from fake Propodus"))
    }
}

struct FailingFactory;

impl CloudTodoStoreFactory for FailingFactory {
    fn build(
        &self,
        _config: &CloudRuntimeConfig,
        _identity: &RepositoryIdentity,
    ) -> Result<Box<dyn TodoStore>, DecapodError> {
        Ok(Box::new(FailingStore))
    }
}

fn parse_todo(args: &[&str]) -> TodoCli {
    let mut argv = vec!["todo".to_string()];
    argv.extend(args.iter().map(|arg| (*arg).to_string()));
    TodoCli::try_parse_from(argv).expect("parse todo CLI")
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn cloud_project() -> TempDir {
    let project = tempfile::tempdir().expect("project tempdir");
    let init = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["init", "--backend", "cloud", "--force", "--proof"])
        .current_dir(project.path())
        .output()
        .expect("init cloud project");
    assert!(
        init.status.success(),
        "cloud init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    git(
        project.path(),
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:DecapodLabs/decapod.git",
        ],
    );
    project
}

#[test]
fn production_cli_dispatch_uses_remote_store_and_never_local_sqlite() {
    let machine = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(machine.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let prev_config = std::env::var_os("XDG_CONFIG_HOME");
    let prev_data = std::env::var_os("XDG_DATA_HOME");
    struct RestoreXdg {
        prev_config: Option<std::ffi::OsString>,
        prev_data: Option<std::ffi::OsString>,
    }
    impl Drop for RestoreXdg {
        fn drop(&mut self) {
            unsafe {
                match &self.prev_config {
                    Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                    None => std::env::remove_var("XDG_CONFIG_HOME"),
                }
                match &self.prev_data {
                    Some(v) => std::env::set_var("XDG_DATA_HOME", v),
                    None => std::env::remove_var("XDG_DATA_HOME"),
                }
            }
        }
    }
    let _restore_xdg = RestoreXdg {
        prev_config,
        prev_data,
    };
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", machine.path());
        std::env::set_var("XDG_DATA_HOME", machine.path());
    }
    let project = cloud_project();
    let data_root = project.path().join(".decapod/data");
    let todo_db = data_root.join("decapod.db");
    assert!(!todo_db.exists(), "test starts without local todo SQLite");
    let store = MockPropodusStore::default();
    let factory = MockFactory {
        store: store.clone(),
        builds: Arc::new(Mutex::new(0)),
        identities: Arc::new(Mutex::new(Vec::new())),
    };
    let decapod_store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };

    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["list", "--format", "json"]),
        &factory,
    )
    .expect("cloud list");
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["add", "CLI boundary task", "--format", "json"]),
        &factory,
    )
    .expect("cloud add");
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["get", "--id", "cloud-cli-1", "--format", "json"]),
        &factory,
    )
    .expect("cloud get");
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["show", "cloud-cli-1", "--format", "json"]),
        &factory,
    )
    .expect("cloud show");
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&[
            "claim",
            "--id",
            "cloud-cli-1",
            "--agent",
            "cloud-cli-agent",
            "--format",
            "json",
        ]),
        &factory,
    )
    .expect("cloud claim");
    let builds_before_renewal = *factory.builds.lock().expect("builds lock");
    for heartbeat in [false, true] {
        let mut args = vec![
            "renew",
            "--id",
            "cloud-cli-1",
            "--agent",
            "cloud-cli-agent",
            "--lease-seconds",
            "300",
        ];
        if heartbeat {
            args.push("--heartbeat");
        }
        let renewal = run_todo_cli_with_cloud_factory(&decapod_store, parse_todo(&args), &factory)
            .expect_err("a hosted claim cannot renew without a custody fence");
        assert!(
            matches!(
                &renewal,
                DecapodError::ValidationError(message)
                    if message.starts_with("CLOUD_CUSTODY_UNBOUND:")
            ),
            "hosted renew (heartbeat={heartbeat}) must reject missing custody before authentication: {renewal}"
        );
        assert!(
            !todo_db.exists(),
            "unbound hosted renewal must not initialize local todo SQLite"
        );
    }
    assert_eq!(
        *factory.builds.lock().expect("builds lock"),
        builds_before_renewal,
        "unbound hosted renewal and heartbeat must not construct a hosted task store"
    );
    let route = BackendRoute::Cloud {
        repository: resolve_repository_identity(project.path()).expect("fixture repository"),
        uri: "invalid fixture URI".into(),
    };
    let context =
        StorageContext::from_route(route, Some("fixture-bearer")).expect("fixture context");
    let adapter = DactylTodoStore::new(context, "DecapodLabs/decapod");
    let renewal = adapter
        .renew_task_lease_blocking("cloud-cli-1", "cloud-cli-agent".into(), 300)
        .expect_err("remote adapter cannot renew without bound hosted custody or remote RPC");
    let adapter_msg = renewal.to_string();
    assert!(
        adapter_msg.contains("CLOUD_CUSTODY_UNBOUND")
            || adapter_msg.contains("Dactyl cloud")
            || adapter_msg.contains("cloud datastore route")
            || adapter_msg.contains("invalid fixture URI"),
        "unexpected adapter error: {adapter_msg}"
    );
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["done", "--id", "cloud-cli-1", "--format", "json"]),
        &factory,
    )
    .expect("cloud done");
    let missing = run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["get", "--id", "missing", "--format", "json"]),
        &factory,
    );
    assert!(
        missing.is_ok(),
        "v1 get must report not_found in its output"
    );

    assert_eq!(
        store.calls(),
        ["list", "add", "list", "list", "claim", "complete", "list"]
    );
    assert_eq!(*factory.builds.lock().expect("builds lock"), 7);
    assert!(
        factory
            .identities
            .lock()
            .expect("identities lock")
            .iter()
            .all(|identity| identity == "DecapodLabs/decapod")
    );
    assert!(
        !todo_db.exists(),
        "cloud CLI must not initialize local todo SQLite"
    );

    let transport_error = run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["list", "--format", "json"]),
        &FailingFactory,
    )
    .expect_err("transport failure must remain an error");
    assert!(
        transport_error
            .to_string()
            .contains("Dactyl cloud todo operation failed"),
        "unexpected transport error: {transport_error}"
    );
    assert!(
        !todo_db.exists(),
        "transport failure must not fall back to SQLite"
    );

    git(
        project.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "git@github.com:someone/decapod.git",
        ],
    );
    run_todo_cli_with_cloud_factory(
        &decapod_store,
        parse_todo(&["list", "--format", "json"]),
        &factory,
    )
    .expect("fork identity must reach the provider boundary");
    assert!(
        factory
            .identities
            .lock()
            .expect("identities lock")
            .last()
            .is_some_and(|identity| identity == "someone/decapod")
    );
    assert_eq!(*factory.builds.lock().expect("builds lock"), 8);
}

#[test]
fn hosted_renewal_preflight_rejects_mismatched_binding_and_preserves_auth_for_bound_candidate() {
    use decapod::core::cloud_workspace::{CloudCustodyRecord, CloudCustodyStore};

    let machine = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(machine.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let prev_config = std::env::var_os("XDG_CONFIG_HOME");
    let prev_data = std::env::var_os("XDG_DATA_HOME");
    let prev_custody = std::env::var_os("DECAPOD_CLOUD_CUSTODY_DIR");
    struct RestoreEnv {
        prev_config: Option<std::ffi::OsString>,
        prev_data: Option<std::ffi::OsString>,
        prev_custody: Option<std::ffi::OsString>,
    }
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            unsafe {
                for (key, val) in [
                    ("XDG_CONFIG_HOME", &self.prev_config),
                    ("XDG_DATA_HOME", &self.prev_data),
                    ("DECAPOD_CLOUD_CUSTODY_DIR", &self.prev_custody),
                ] {
                    match val {
                        Some(v) => std::env::set_var(key, v),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }
    let _restore_env = RestoreEnv {
        prev_config,
        prev_data,
        prev_custody,
    };
    let custody_dir = machine.path().join("cloud-custody");
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", machine.path());
        std::env::set_var("XDG_DATA_HOME", machine.path());
        std::env::set_var("DECAPOD_CLOUD_CUSTODY_DIR", &custody_dir);
    }

    let project = cloud_project();
    let data_root = project.path().join(".decapod/data");
    let todo_db = data_root.join("decapod.db");
    let decapod_store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    let factory = MockFactory {
        store: MockPropodusStore::default(),
        builds: Arc::new(Mutex::new(0)),
        identities: Arc::new(Mutex::new(Vec::new())),
    };
    let custody_store = CloudCustodyStore::at(&custody_dir);
    let canonical_project = project
        .path()
        .canonicalize()
        .unwrap_or_else(|_| project.path().to_path_buf());

    // 1. Mismatched actor or repository custody record must still fail closed with
    //    CLOUD_CUSTODY_UNBOUND before Cloud contact or hosted store construction.
    let mismatched = CloudCustodyRecord {
        version: 1,
        origin: "https://api.dactyl.example".into(),
        project_id: "other-org/other-repo".into(),
        repository: Some("other-org/other-repo".into()),
        task_id: "cloud-cli-1".into(),
        task_title: "Mismatched repo task".into(),
        native_task_version: 1,
        workspace_id: "ws_mismatched".into(),
        worktree_path: canonical_project.clone(),
        branch: "agent/other/cloud-cli-1".into(),
        actor: "other-agent".into(),
        custody_id: "custody_mismatched".into(),
        pending_operation_id: None,
        pending_custody_id: None,
        pending_native_task_version: None,
        task_revision: Some(1),
        fencing_generation: Some(1),
        expires_at: None,
        invocation_id: None,
        container_expected: false,
        container_runtime: None,
        container_name: None,
        container_id: None,
    };
    custody_store
        .save(&canonical_project, &mismatched)
        .expect("save mismatched custody");

    for heartbeat in [false, true] {
        let mut args = vec![
            "renew",
            "--id",
            "cloud-cli-1",
            "--agent",
            "cloud-cli-agent",
            "--lease-seconds",
            "300",
        ];
        if heartbeat {
            args.push("--heartbeat");
        }
        let err = run_todo_cli_with_cloud_factory(&decapod_store, parse_todo(&args), &factory)
            .expect_err("mismatched custody must fail before Cloud contact");
        assert!(
            matches!(
                &err,
                DecapodError::ValidationError(message)
                    if message.starts_with("CLOUD_CUSTODY_UNBOUND:")
            ),
            "expected CLOUD_CUSTODY_UNBOUND for mismatched custody (heartbeat={heartbeat}), got: {err}"
        );
    }
    assert_eq!(
        *factory.builds.lock().expect("builds lock"),
        0,
        "mismatched custody preflight must not construct a hosted task store"
    );
    assert!(!todo_db.exists());

    // 2. Compatible local custody binding passes preflight and proceeds to live
    //    Cloud authentication/routing (never returning CLOUD_CUSTODY_UNBOUND
    //    or bypassing Cloud auth when unauthenticated).
    let bound = CloudCustodyRecord {
        project_id: "DecapodLabs/decapod".into(),
        repository: Some("DecapodLabs/decapod".into()),
        actor: "cloud-cli-agent".into(),
        workspace_id: "ws_bound_2336".into(),
        custody_id: "custody_bound_2336".into(),
        branch: "agent/cloud-cli-agent/cloud-cli-1".into(),
        fencing_generation: Some(2),
        ..mismatched
    };
    custody_store
        .save(&canonical_project, &bound)
        .expect("save bound custody");

    for heartbeat in [false, true] {
        let mut args = vec![
            "renew",
            "--id",
            "cloud-cli-1",
            "--agent",
            "cloud-cli-agent",
            "--lease-seconds",
            "300",
        ];
        if heartbeat {
            args.push("--heartbeat");
        }
        let err = run_todo_cli_with_cloud_factory(&decapod_store, parse_todo(&args), &factory)
            .expect_err("bound custody without Cloud credentials must fail at live auth");
        let msg = err.to_string();
        assert!(
            !msg.contains("CLOUD_CUSTODY_UNBOUND"),
            "bound custody candidate must reach live Cloud auth instead of CLOUD_CUSTODY_UNBOUND (heartbeat={heartbeat}): {msg}"
        );
        assert!(
            matches!(
                &err,
                DecapodError::CloudAuth(_) | DecapodError::ValidationError(_)
            ),
            "expected typed Cloud auth/control error for bound custody without credentials (heartbeat={heartbeat}), got: {err}"
        );
    }
    assert_eq!(
        *factory.builds.lock().expect("builds lock"),
        0,
        "bound hosted renewal uses custody transport and never builds a task store"
    );
    assert!(
        !todo_db.exists(),
        "bound hosted renewal failure must never initialize local todo SQLite"
    );
}

#[test]
fn mixed_worktree_routing_honors_invoking_workspace_in_both_directions() {
    use decapod::core::store::{Store, StoreKind};
    use decapod::core::todo::run_todo_cli_with_cloud_factory_in_workspace;
    use std::fs;

    // Direction 1: local root checkout with populated local SQLite + cloud worktree.
    let local_root = TempDir::new().expect("local_root tempdir");
    git(local_root.path(), &["init"]);
    git(local_root.path(), &["config", "user.name", "Decapod Test"]);
    git(
        local_root.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(
        local_root.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );
    fs::create_dir_all(local_root.path().join(".decapod")).expect("create .decapod");
    fs::write(
        local_root.path().join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"local\"\n",
    )
    .expect("write local config");
    git(local_root.path(), &["add", "."]);
    git(local_root.path(), &["commit", "-m", "init"]);

    let local_store = Store {
        kind: StoreKind::Repo,
        root: local_root.path().join(".decapod/data"),
    };
    fs::create_dir_all(&local_store.root).expect("create local store");
    run_todo_cli_with_cloud_factory(
        &local_store,
        parse_todo(&["add", "ROOT_LOCAL_SENTINEL"]),
        &FailingFactory,
    )
    .expect("seed local root task");

    let cloud_wt = TempDir::new().expect("cloud worktree tempdir");
    let cloud_wt_path = cloud_wt.path().join("wt");
    git(
        local_root.path(),
        &[
            "worktree",
            "add",
            "-b",
            "cloud-wt",
            cloud_wt_path.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(cloud_wt_path.join(".decapod")).expect("create cloud wt .decapod");
    fs::write(
        cloud_wt_path.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"cloud\"\n",
    )
    .expect("write cloud wt config");

    let store = MockPropodusStore::default();
    let factory = MockFactory {
        store: store.clone(),
        builds: Arc::new(Mutex::new(0)),
        identities: Arc::new(Mutex::new(Vec::new())),
    };
    run_todo_cli_with_cloud_factory_in_workspace(
        &local_store,
        &cloud_wt_path,
        parse_todo(&["list", "--format", "json"]),
        &factory,
    )
    .expect("cloud worktree must route via cloud factory even with local root");
    assert_eq!(store.calls(), ["list"]);
    assert!(
        !cloud_wt_path.join(".decapod/data/todo.db").exists(),
        "cloud worktree must not create local todo.db"
    );

    // Direction 2: cloud root checkout + local worktree.
    let cloud_root = TempDir::new().expect("cloud_root tempdir");
    git(cloud_root.path(), &["init"]);
    git(cloud_root.path(), &["config", "user.name", "Decapod Test"]);
    git(
        cloud_root.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(
        cloud_root.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ],
    );
    fs::create_dir_all(cloud_root.path().join(".decapod")).expect("create .decapod");
    fs::write(
        cloud_root.path().join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"cloud\"\n",
    )
    .expect("write cloud root config");
    git(cloud_root.path(), &["add", "."]);
    git(cloud_root.path(), &["commit", "-m", "init"]);

    let local_wt = TempDir::new().expect("local worktree tempdir");
    let local_wt_path = local_wt.path().join("wt");
    git(
        cloud_root.path(),
        &[
            "worktree",
            "add",
            "-b",
            "local-wt",
            local_wt_path.to_str().unwrap(),
        ],
    );
    fs::create_dir_all(local_wt_path.join(".decapod")).expect("create local wt .decapod");
    fs::write(
        local_wt_path.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[init]\ndiagram_style = \"mermaid\"\nentrypoints = []\n[repo]\nbackend = \"local\"\n",
    )
    .expect("write local wt config");

    let cloud_root_store = Store {
        kind: StoreKind::Repo,
        root: cloud_root.path().join(".decapod/data"),
    };
    fs::create_dir_all(&cloud_root_store.root).expect("create local data dir");
    let failing_factory = FailingFactory;
    run_todo_cli_with_cloud_factory_in_workspace(
        &cloud_root_store,
        &local_wt_path,
        parse_todo(&["add", "LOCAL_WORKTREE_TASK", "--format", "json"]),
        &failing_factory,
    )
    .expect("local worktree must use local SQLite even with cloud root");
    assert!(
        cloud_root_store.root.join("decapod.db").exists(),
        "local worktree under cloud root must persist in canonical local decapod.db"
    );
    run_todo_cli_with_cloud_factory_in_workspace(
        &cloud_root_store,
        &local_wt_path,
        parse_todo(&["get", "--id", "missing", "--format", "json"]),
        &failing_factory,
    )
    .expect("local worktree get under cloud root must stay local");
}

#[test]
fn cloud_non_todo_stores_and_rpc_stdin_fail_closed_without_sqlite_fallback() {
    use std::io::Write;
    use std::process::Stdio;

    let project = cloud_project();
    git(project.path(), &["config", "user.name", "Decapod Test"]);
    git(
        project.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(project.path(), &["add", "."]);
    git(project.path(), &["commit", "-m", "cloud root"]);

    let db_path = project.path().join(".decapod/data/decapod.db");
    assert!(!db_path.exists());

    let home = tempfile::tempdir().unwrap();
    // Non-todo subsystems & local compaction must fail closed with zero SQLite fallback.
    for args in [
        vec!["knowledge", "list"],
        vec!["federation", "list"],
        vec!["data", "compact", "--dry-run", "--format", "json"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(&args)
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env("DECAPOD_AGENT_ID", "cloud-boundary-test")
            .current_dir(project.path())
            .output()
            .expect("run cloud blocked command");
        assert!(
            !out.status.success(),
            "non-todo cloud command {:?} must fail closed",
            args
        );
        assert!(
            !db_path.exists(),
            "non-todo command {:?} must never create decapod.db",
            args
        );
    }

    // `decapod rpc --stdin` with store.upsert / store.query must fail closed without creating SQLite.
    for op in ["store.upsert", "store.query"] {
        let payload = serde_json::json!({
            "op": op,
            "id": format!("req-{op}"),
            "params": {"entity": "knowledge", "query": {"text": "probe"}}
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(["rpc", "--stdin"])
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env("DECAPOD_AGENT_ID", "cloud-boundary-test")
            .current_dir(project.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn rpc stdin");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            !out.status.success(),
            "cloud rpc --stdin {op} must fail closed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !db_path.exists(),
            "cloud rpc --stdin {op} must never create decapod.db"
        );
    }
}

#[test]
fn cloud_expired_session_renewal_never_creates_local_sqlite_database() {
    let project = cloud_project();
    git(project.path(), &["config", "user.name", "Decapod Test"]);
    git(
        project.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(project.path(), &["add", "."]);
    git(project.path(), &["commit", "-m", "cloud root"]);

    // Seed an expired session record for `cloud-expired-agent` before running a session-checked CLI command.
    let sessions_dir = project.path().join(".decapod/sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let expired_record = serde_json::json!({
        "agent_id": "cloud-expired-agent",
        "token": "tok_expired_test",
        "password_hash": "deadbeef",
        "issued_at_epoch_secs": 1,
        "expires_at_epoch_secs": 2
    });
    std::fs::write(
        sessions_dir.join("cloud-expired-agent.session.json"),
        serde_json::to_vec_pretty(&expired_record).unwrap(),
    )
    .unwrap();

    let db_path = project.path().join(".decapod/data/decapod.db");
    assert!(!db_path.exists());

    let home = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["workspace", "status"])
        .env("HOME", home.path())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env("DECAPOD_AGENT_ID", "cloud-expired-agent")
        .current_dir(project.path())
        .output()
        .expect("run workspace status with expired cloud session");
    assert!(
        out.status.success(),
        "workspace status must auto-renew expired cloud session cleanly: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !db_path.exists(),
        "expired cloud session renewal must never create .decapod/data/decapod.db"
    );
}

#[test]
fn cloud_mcp_and_integration_preserve_zero_sqlite_and_fail_closed_store_mutations() {
    use std::io::Write;
    use std::process::Stdio;
    let project = cloud_project();
    git(project.path(), &["config", "user.name", "Decapod Test"]);
    git(
        project.path(),
        &["config", "user.email", "test@example.invalid"],
    );
    git(project.path(), &["add", "."]);
    git(project.path(), &["commit", "-m", "cloud root"]);

    let db_path = project.path().join(".decapod/data/decapod.db");
    assert!(!db_path.exists());

    let home = tempfile::tempdir().unwrap();

    // 1. Read-only MCP schema/config & integration matrix/a2a card run cleanly in Cloud mode without creating decapod.db.
    for args in [
        &["mcp", "schema"][..],
        &["integration", "harness", "matrix"][..],
        &["integration", "harness", "generate", "--harness", "codex"][..],
        &["a2a", "card"][..],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(args)
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env("DECAPOD_AGENT_ID", "cloud-interop-agent")
            .current_dir(project.path())
            .output()
            .expect("run cloud interop command");
        assert!(
            out.status.success(),
            "cloud command {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !db_path.exists(),
            "cloud command {:?} created decapod.db",
            args
        );
    }

    // 2. Seed an active Cloud session record + isolated git worktree, then prove MCP --allow-mutations
    //    admits read-only discovery while refusing non-todo local store ops (`store.upsert`) fail-closed!
    use sha2::{Digest, Sha256};
    let sess_pw = "cloud-mcp-secret";
    let cloud_token = "cloud_01m8fpx21aa2r0ndtesttoken";
    let mut hasher = Sha256::new();
    hasher.update(cloud_token.as_bytes());
    hasher.update(b":");
    hasher.update(sess_pw.as_bytes());
    let password_hash: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let sessions_dir = project.path().join(".decapod/managed/sessions");
    std::fs::create_dir_all(&sessions_dir).unwrap();
    let active_record = serde_json::json!({
        "agent_id": "cloud-interop-agent",
        "token": cloud_token,
        "password_hash": password_hash,
        "issued_at_epoch_secs": 1_700_000_000_u64,
        "expires_at_epoch_secs": 4_102_444_800_u64
    });
    std::fs::write(
        sessions_dir.join("cloud-interop-agent.json"),
        serde_json::to_vec_pretty(&active_record).unwrap(),
    )
    .unwrap();

    let wt_dir = project.path().join(".decapod/workspaces/cloud-mcp-wt");
    git(
        project.path(),
        &[
            "worktree",
            "add",
            "-b",
            "agent/cloud-interop-agent/cloud-mcp",
            wt_dir.to_str().unwrap(),
        ],
    );

    let mcp_req = concat!(
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2025-03-26\",\"capabilities\":{}}}\n",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\",\"params\":{}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"decapod_interop_manifest\",\"arguments\":{\"validate\":true}}}\n",
        "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"decapod_governed_mutate\",\"arguments\":{\"op\":\"store.upsert\",\"params\":{\"entity\":\"knowledge\"}}}}\n"
    );
    let mut mcp_child = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["mcp", "serve", "--framing", "jsonl", "--allow-mutations"])
        .env("HOME", home.path())
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env("DECAPOD_AGENT_ID", "cloud-interop-agent")
        .env("DECAPOD_SESSION_PASSWORD", sess_pw)
        .current_dir(&wt_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cloud mcp serve");
    mcp_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(mcp_req.as_bytes())
        .unwrap();
    let mcp_out = mcp_child.wait_with_output().unwrap();
    assert!(
        mcp_out.status.success(),
        "cloud mcp serve failed: {}",
        String::from_utf8_lossy(&mcp_out.stderr)
    );
    let responses: Vec<serde_json::Value> = String::from_utf8_lossy(&mcp_out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(responses.len(), 3);
    assert_eq!(responses[1]["result"]["isError"], serde_json::json!(false));
    assert_eq!(responses[2]["result"]["isError"], serde_json::json!(true));
    let denial_text = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(
        denial_text.contains("cloud_backend_unavailable"),
        "expected cloud_backend_unavailable denial, got: {denial_text}"
    );
    assert!(!db_path.exists());
    assert!(!wt_dir.join(".decapod/data/decapod.db").exists());
}
