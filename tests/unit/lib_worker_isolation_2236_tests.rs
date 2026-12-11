use super::*;
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[test]
fn build_validation_worker_command_scrubs_ambient_credentials_and_pins_actor() {
    let store = Store {
        kind: StoreKind::Repo,
        root: PathBuf::from("/tmp/example/.decapod/data"),
    };
    let cmd = build_validation_worker_command(
        Path::new("/usr/local/bin/decapod"),
        &store,
        Path::new("/tmp/example"),
        Path::new("/tmp/example/.decapod/workspaces/wt-alpha"),
        "actor-alpha",
        false,
        true,
        false,
        Path::new("/tmp/progress.json"),
    );

    let envs: Vec<(&OsStr, Option<&OsStr>)> = cmd.get_envs().collect();
    // Credentials and ambient correlation variables must be explicitly removed,
    // never inherited from the parent host process.
    for scrubbed in [
        "DECAPOD_AGENT_PROVIDER",
        "DECAPOD_SESSION_ID",
        "DECAPOD_SESSION_PASSWORD",
        "DECAPOD_TASK_ID",
        "DECAPOD_CORRELATION_ID",
        "DECAPOD_CAUSATION_ID",
        "DECAPOD_IDEMPOTENCY_KEY",
    ] {
        assert_eq!(
            envs.iter().rfind(|(k, _)| *k == OsStr::new(scrubbed)),
            Some(&(OsStr::new(scrubbed), None)),
            "supervised worker must explicitly scrub {scrubbed}"
        );
    }

    // Explicit request actor must be pinned to both DECAPOD_VALIDATE_ACTOR and DECAPOD_AGENT_ID.
    assert_eq!(
        envs.iter()
            .rfind(|(k, _)| *k == OsStr::new("DECAPOD_VALIDATE_ACTOR")),
        Some(&(
            OsStr::new("DECAPOD_VALIDATE_ACTOR"),
            Some(OsStr::new("actor-alpha"))
        ))
    );
    assert_eq!(
        envs.iter()
            .rfind(|(k, _)| *k == OsStr::new("DECAPOD_AGENT_ID")),
        Some(&(
            OsStr::new("DECAPOD_AGENT_ID"),
            Some(OsStr::new("actor-alpha"))
        ))
    );
    assert_eq!(
        envs.iter()
            .rfind(|(k, _)| *k == OsStr::new("DECAPOD_VALIDATE_WORKER")),
        Some(&(OsStr::new("DECAPOD_VALIDATE_WORKER"), Some(OsStr::new("1"))))
    );
}

#[test]
fn embedded_host_worker_dispatch_fails_closed_with_unsupported_profile() {
    let store = Store {
        kind: StoreKind::Repo,
        root: PathBuf::from("/tmp/nonexistent/.decapod/data"),
    };
    let err = run_validation_in_child_process_for_actor(
        &store,
        Path::new("/tmp/nonexistent"),
        Path::new("/tmp/nonexistent"),
        "actor-alpha",
        false,
        false,
        false,
        Duration::from_secs(5),
        false,
        None,
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("VALIDATE_WORKER_UNSUPPORTED_PROFILE"),
        "expected typed VALIDATE_WORKER_UNSUPPORTED_PROFILE error, got: {err}"
    );
}

#[cfg(unix)]
#[test]
fn supervise_piped_child_kills_and_reaps_promptly_on_cancellation() {
    let mut cmd = std::process::Command::new("sleep");
    cmd.arg("30").stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = cmd.spawn().expect("spawn sleep child");

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancelled);
    let trigger_thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        cancel_trigger.store(true, Ordering::Release);
    });

    let started = Instant::now();
    let outcome =
        supervise_piped_child_with_cancellation(child, Duration::from_secs(10), Some(&cancelled))
            .expect("supervise child");
    let elapsed = started.elapsed();
    trigger_thread.join().expect("join cancel trigger");

    assert!(
        matches!(outcome, PipedChildOutput::Cancelled),
        "expected PipedChildOutput::Cancelled"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "cancellation should terminate worker promptly, elapsed={elapsed:?}"
    );
}

#[test]
fn post_effect_cancellation_distinguishes_mutating_from_read_only_ops() {
    let cancelled = AtomicBool::new(true);

    let read_err = core::library_seam::check_cancelled_post_effect(
        Some(&cancelled),
        core::library_seam::is_op_mutating("workspace.status"),
    )
    .unwrap_err();
    assert!(
        read_err.to_string().contains("CANCELLED_PRE_EFFECT")
            && !read_err
                .to_string()
                .contains("CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED"),
        "read-only op should report clean CANCELLED_PRE_EFFECT, got: {read_err}"
    );

    let write_err = core::library_seam::check_cancelled_post_effect(
        Some(&cancelled),
        core::library_seam::is_op_mutating("todo.claim"),
    )
    .unwrap_err();
    assert!(
        write_err
            .to_string()
            .contains("CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED"),
        "mutating op should report CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED, got: {write_err}"
    );
}

#[test]
fn validation_progress_snapshot_preserves_active_gate_and_completed_actions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let progress_path = dir.path().join("progress.json");

    // Legacy progress payload without completed_actions still parses cleanly.
    std::fs::write(
        &progress_path,
        r#"{"gate":"validate_project_specs_docs","state":"running","elapsed_ms":null}"#,
    )
    .expect("write legacy progress");
    let legacy = read_validation_progress_snapshot(&progress_path).expect("parse legacy snapshot");
    assert_eq!(legacy.gate.as_deref(), Some("validate_project_specs_docs"));
    assert_eq!(legacy.state.as_deref(), Some("running"));
    assert_eq!(legacy.elapsed_ms, None);
    assert!(legacy.completed_actions.is_empty());
    assert_eq!(
        format_validation_progress_hint(Some(&legacy)),
        " Active gate: validate_project_specs_docs (running)."
    );

    // Rich progress payload preserves completed worker refresh actions and elapsed time.
    std::fs::write(
        &progress_path,
        r#"{
            "gate":"validate_project_specs_docs",
            "state":"completed",
            "elapsed_ms":3400,
            "completed_actions":[
                {
                    "action":"refresh_project_specs",
                    "outcome":"refreshed",
                    "detail":"Refreshed living specs manifest after spec content drift."
                }
            ]
        }"#,
    )
    .expect("write rich progress");
    let rich = read_validation_progress_snapshot(&progress_path).expect("parse rich snapshot");
    assert_eq!(rich.gate.as_deref(), Some("validate_project_specs_docs"));
    assert_eq!(rich.state.as_deref(), Some("completed"));
    assert_eq!(rich.elapsed_ms, Some(3400));
    assert_eq!(rich.completed_actions.len(), 1);
    assert_eq!(rich.completed_actions[0].action, "refresh_project_specs");
    assert_eq!(
        format_validation_progress_hint(Some(&rich)),
        " Active gate: validate_project_specs_docs (completed, elapsed 3400ms)."
    );

    // Corrupt or absent progress files fail safely to None without panicking.
    std::fs::write(&progress_path, "{not-json").expect("write corrupt progress");
    assert!(read_validation_progress_snapshot(&progress_path).is_none());
    assert!(read_validation_progress_snapshot(&dir.path().join("missing.json")).is_none());
}
