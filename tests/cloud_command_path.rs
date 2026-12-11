use anyhow::Result;
use async_trait::async_trait;
use decapod::core::storage::{Task, TodoStore};
use decapod::core::todo::{ClaimMode, TodoCommand, run_cloud_todo_command_with_store};
use std::sync::{Arc, Mutex};
use tempfile::tempdir;

#[derive(Clone, Default)]
struct RecordingStore {
    calls: Arc<Mutex<Vec<String>>>,
    tasks: Arc<Mutex<Vec<Task>>>,
}

impl RecordingStore {
    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("calls lock").clone()
    }
}

#[async_trait]
impl TodoStore for RecordingStore {
    async fn list_tasks(&self) -> Result<Vec<Task>> {
        self.calls.lock().expect("calls lock").push("list".into());
        Ok(self.tasks.lock().expect("tasks lock").clone())
    }

    async fn get_task(&self, id: &str) -> Result<Option<Task>> {
        self.calls.lock().expect("calls lock").push("get".into());
        Ok(self
            .tasks
            .lock()
            .expect("tasks lock")
            .iter()
            .find(|task| task.id == id)
            .cloned())
    }

    async fn add_task(&self, mut task: Task, _actor: String, _intent: String) -> Result<Task> {
        self.calls.lock().expect("calls lock").push("add".into());
        task.id = "cloud-1".to_string();
        self.tasks.lock().expect("tasks lock").push(task.clone());
        Ok(task)
    }

    async fn claim_task(&self, id: &str, _actor: String) -> Result<Task> {
        self.calls.lock().expect("calls lock").push("claim".into());
        let mut tasks = self.tasks.lock().expect("tasks lock");
        let task = tasks.iter_mut().find(|task| task.id == id).expect("task");
        task.assignee = Some("agent-two".to_string());
        Ok(task.clone())
    }

    async fn release_task(&self, id: &str, _actor: String) -> Result<Task> {
        self.calls
            .lock()
            .expect("calls lock")
            .push("release".into());
        let mut tasks = self.tasks.lock().expect("tasks lock");
        let task = tasks.iter_mut().find(|task| task.id == id).expect("task");
        task.status = "open".to_string();
        task.assignee = None;
        Ok(task.clone())
    }

    async fn complete_task(&self, id: &str, _actor: String, _resolution: String) -> Result<Task> {
        self.calls
            .lock()
            .expect("calls lock")
            .push("complete".into());
        let mut tasks = self.tasks.lock().expect("tasks lock");
        let task = tasks.iter_mut().find(|task| task.id == id).expect("task");
        task.status = "completed".to_string();
        Ok(task.clone())
    }
}

struct AgentIdGuard(Option<String>);

impl AgentIdGuard {
    fn set(value: &str) -> Self {
        let prev = std::env::var("DECAPOD_AGENT_ID").ok();
        // SAFETY: single-test integration binary; restored on drop.
        unsafe { std::env::set_var("DECAPOD_AGENT_ID", value) };
        Self(prev)
    }
}

impl Drop for AgentIdGuard {
    fn drop(&mut self) {
        // SAFETY: single-test integration binary; restores prior env state.
        unsafe {
            match &self.0 {
                Some(prev) => std::env::set_var("DECAPOD_AGENT_ID", prev),
                None => std::env::remove_var("DECAPOD_AGENT_ID"),
            }
        }
    }
}

#[test]
fn active_cloud_commands_use_the_storage_adapter_without_local_fallback() {
    let _agent_guard = AgentIdGuard::set("agent-two");
    let root = tempdir().expect("tempdir");
    let store = RecordingStore::default();

    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Add {
            title: "shared cloud task".into(),
            description: String::new(),
            priority: "medium".into(),
            tags: String::new(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: String::new(),
            dir: None,
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
        &store,
    )
    .expect("cloud add");

    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::List {
            status: "open".into(),
            scope: None,
            tags: None,
            title_search: None,
            dir: None,
        },
        &store,
    )
    .expect("cloud list");
    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Get {
            id: "cloud-1".into(),
        },
        &store,
    )
    .expect("cloud get");
    let shared_err = run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Claim {
            id: "cloud-1".into(),
            agent: Some("agent-two".into()),
            mode: ClaimMode::Shared,
            lease_seconds: None,
            intent_anchor: None,
        },
        &store,
    )
    .expect_err("cloud backend must fail closed on unsupported --mode shared");
    assert!(
        shared_err
            .to_string()
            .contains("CLOUD_CLAIM_MODE_UNSUPPORTED"),
        "unexpected shared claim error: {shared_err}"
    );
    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Claim {
            id: "cloud-1".into(),
            agent: Some("agent-two".into()),
            mode: ClaimMode::Exclusive,
            lease_seconds: None,
            intent_anchor: None,
        },
        &store,
    )
    .expect("cloud claim");
    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Release {
            id: "cloud-1".into(),
        },
        &store,
    )
    .expect("cloud release");
    run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Done {
            id: Some("cloud-1".into()),
            id_positional: None,
            validated: false,
            commit: None,
            artifact: vec![],
            expected_revision: None,
        },
        &store,
    )
    .expect("cloud complete");

    assert_eq!(
        store.calls(),
        ["add", "list", "get", "claim", "release", "complete"]
    );
}

#[test]
fn cloud_claim_refuses_unsupported_options_before_storage_dispatch() {
    let root = tempdir().expect("tempdir");
    let store = RecordingStore::default();

    for (mode, lease_seconds, intent_anchor, expected) in [
        (
            ClaimMode::Shared,
            None,
            None,
            "CLOUD_CLAIM_MODE_UNSUPPORTED",
        ),
        (
            ClaimMode::Exclusive,
            Some(15),
            None,
            "CLOUD_LEASE_TTL_INVALID",
        ),
        (
            ClaimMode::Exclusive,
            None,
            Some("intent:review".into()),
            "CLOUD_CLAIM_INTENT_ANCHOR_UNSUPPORTED",
        ),
    ] {
        let error = run_cloud_todo_command_with_store(
            root.path(),
            &TodoCommand::Claim {
                id: "cloud-task".into(),
                agent: Some("contributor".into()),
                mode,
                lease_seconds,
                intent_anchor,
            },
            &store,
        )
        .expect_err("unsupported request must be refused");
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert!(store.calls().is_empty());
    assert!(!root.path().join(".decapod/data/decapod.db").exists());
}

#[test]
fn cloud_unvalidated_done_refuses_expected_revision_fail_closed() {
    let root = tempdir().expect("tempdir");
    let store = RecordingStore::default();

    let error = run_cloud_todo_command_with_store(
        root.path(),
        &TodoCommand::Done {
            id: Some("cloud-1".into()),
            id_positional: None,
            validated: false,
            commit: None,
            artifact: vec![],
            expected_revision: Some(0),
        },
        &store,
    )
    .expect_err("cloud unvalidated done with expected_revision must fail closed");
    assert!(
        error
            .to_string()
            .contains("CLOUD_CONDITIONAL_REVISION_UNSUPPORTED"),
        "expected CLOUD_CONDITIONAL_REVISION_UNSUPPORTED, got: {error}"
    );
    assert!(
        store.calls().is_empty(),
        "unsupported cloud conditional done must not dispatch storage write"
    );
}
