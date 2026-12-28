use super::*;
use crate::core::{db, events};
use std::sync::{Arc, Barrier};

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    // Broker mutations evaluate policy against the initialized runtime store.
    // An events-only file is not a substitute for the TODO-owned policy schema.
    crate::core::todo::initialize_todo_db(&root.path().join(".decapod/data")).unwrap();
    init_workunit(root.path(), "task_test", "intent:test").unwrap();
    root
}

#[test]
fn journal_initializes_and_fences_prepared_manifest_updates() {
    let root = fixture();
    let status = workunit_journal_status(root.path(), "task_test").unwrap();
    assert_eq!(status.generation, Some(1));
    assert_eq!(status.projection_state, "current");
    assert!(!status.resumable);
    let mut first = load_workunit(root.path(), "task_test").unwrap();
    let mut stale = first.clone();
    first.state_refs.push("state:first".into());
    stale.state_refs.push("state:stale".into());
    write_workunit_checked(root.path(), &first, "first-update", 1).unwrap();
    let error = write_workunit_checked(root.path(), &stale, "stale-update", 1).unwrap_err();
    assert!(error.to_string().contains("WORKUNIT_GENERATION_CONFLICT"));
    assert_eq!(load_workunit(root.path(), "task_test").unwrap(), first);
    assert!(
        write_workunit(root.path(), &stale)
            .unwrap_err()
            .to_string()
            .contains("EXPECTED_GENERATION")
    );
}

#[test]
fn duplicate_operations_are_idempotent_but_changed_bytes_conflict() {
    let root = fixture();
    let mut manifest = load_workunit(root.path(), "task_test").unwrap();
    manifest.state_refs.push("state:first".into());
    write_workunit_checked(root.path(), &manifest, "one-operation", 1).unwrap();
    write_workunit_checked(root.path(), &manifest, "one-operation", 1).unwrap();
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 2);
    manifest.state_refs.push("state:changed".into());
    assert!(
        write_workunit_checked(root.path(), &manifest, "one-operation", 1)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_OPERATION_CONFLICT")
    );
}

#[test]
fn interrupted_projection_publication_recovers_exactly_without_another_event() {
    let root = fixture();
    let previous = journal_records(root.path(), "task_test")
        .unwrap()
        .pop()
        .unwrap();
    let mut changed = previous.manifest.clone();
    changed.state_refs.push("state:committed".into());
    append_snapshot(
        root.path(),
        &changed,
        "interrupted",
        "mutation",
        1,
        None,
        Default::default(),
    )
    .unwrap();
    assert!(
        load_workunit(root.path(), "task_test")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_RECOVERY_REQUIRED")
    );
    let first = recover_workunit(root.path(), "task_test").unwrap();
    let second = recover_workunit(root.path(), "task_test").unwrap();
    assert_eq!(first, second);
    assert_eq!(first.generation, Some(2));
    assert!(!first.resumable);
    assert_eq!(load_workunit(root.path(), "task_test").unwrap(), changed);
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 2);
}

#[test]
fn truncated_projection_recovers_but_unknown_valid_contents_are_preserved() {
    let root = fixture();
    let path = workunit_path(root.path(), "task_test").unwrap();
    fs::write(&path, b"{\"task_id\":").unwrap();
    recover_workunit(root.path(), "task_test").unwrap();
    let mut unknown = load_workunit(root.path(), "task_test").unwrap();
    unknown.intent_ref = "intent:unrecognized".into();
    fs::write(&path, serde_json::to_vec(&unknown).unwrap()).unwrap();
    assert!(
        recover_workunit(root.path(), "task_test")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROJECTION_CONFLICT")
    );
    assert_eq!(
        load_workunit_projection(root.path(), "task_test").unwrap(),
        unknown
    );
}

#[test]
fn conflicting_or_corrupt_journal_never_repairs_projection() {
    let root = fixture();
    let path = workunit_path(root.path(), "task_test").unwrap();
    let original = fs::read(&path).unwrap();
    let data = root.path().join(".decapod/data");
    let db_path = events::canonical_db_path(&data);
    let conn = db::db_connect(&db_path.to_string_lossy()).unwrap();
    let mut record = journal_records_on_conn(&conn, "task_test")
        .unwrap()
        .pop()
        .unwrap();
    record.manifest.intent_ref = "intent:corrupt".into();
    conn.execute(
        "UPDATE events SET payload = ?1 WHERE event_id = ?2",
        db::params![serde_json::to_string(&record).unwrap(), record.event_id],
    )
    .unwrap();
    drop(conn);
    assert!(
        recover_workunit(root.path(), "task_test")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_JOURNAL_INVALID")
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn reordered_predecessor_is_rejected_even_with_recomputed_record_hash() {
    let root = fixture();
    add_state_ref(root.path(), "task_test", "state:next").unwrap();
    let data = root.path().join(".decapod/data");
    let conn = db::db_connect(&events::canonical_db_path(&data).to_string_lossy()).unwrap();
    let mut record = journal_records_on_conn(&conn, "task_test")
        .unwrap()
        .pop()
        .unwrap();
    record.predecessor = Some("sha256:wrong-predecessor".into());
    record.record_hash = record_hash(&record).unwrap();
    conn.execute(
        "UPDATE events SET payload = ?1 WHERE event_id = ?2",
        db::params![serde_json::to_string(&record).unwrap(), record.event_id],
    )
    .unwrap();
    drop(conn);
    assert!(
        workunit_journal_status(root.path(), "task_test")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_JOURNAL_CONFLICT")
    );
}

#[test]
fn concurrent_read_modify_write_preserves_every_attachment() {
    let root = fixture();
    let barrier = Arc::new(Barrier::new(8));
    let mut threads = Vec::new();
    for index in 0..8 {
        let path = root.path().to_path_buf();
        let barrier = barrier.clone();
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            let state_ref = format!("state:{index}");
            // The outer document lock can refuse admission before any mutation.
            // Never retry a journal or write error, whose effect could be unknown.
            let mut retries = 2;
            loop {
                match add_state_ref(&path, "task_test", &state_ref) {
                    Ok(_) => break,
                    Err(error::DecapodError::ValidationError(msg))
                        if retries > 0 && msg.starts_with("GOVERNANCE_LOCK_BUSY:") =>
                    {
                        retries -= 1;
                    }
                    Err(err) => panic!("{state_ref}: {err}"),
                }
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        load_workunit(root.path(), "task_test").unwrap().state_refs,
        (0..8).map(|i| format!("state:{i}")).collect::<Vec<_>>()
    );
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 9);
}

#[test]
fn legacy_baseline_is_explicit_and_does_not_reanimate_verified_proof() {
    let root = tempfile::tempdir().unwrap();
    crate::core::todo::initialize_todo_db(&root.path().join(".decapod/data")).unwrap();
    let manifest = WorkUnitManifest {
        task_id: "legacy_task".into(),
        intent_ref: "intent:legacy".into(),
        spec_refs: vec![],
        state_refs: vec![],
        proof_plan: vec!["check".into()],
        proof_results: vec![WorkUnitProofResult {
            gate: "check".into(),
            status: "pass".into(),
            artifact_ref: None,
            evaluator_epoch: None,
            validation_epoch: None,
        }],
        validation_epoch: None,
        validation_record: None,
        status: WorkUnitStatus::Verified,
    };
    publish_projection(root.path(), &manifest).unwrap();
    assert_eq!(
        workunit_journal_status(root.path(), "legacy_task")
            .unwrap()
            .projection_state,
        "legacy_unjournaled"
    );
    let baseline = with_workunit_lock(root.path(), || {
        baseline_if_needed(root.path(), "legacy_task")
    })
    .unwrap();
    assert_eq!(baseline.kind, "legacy_baseline");
    assert!(baseline.legacy_baseline);
    assert!(baseline.binding.is_none());
    fs::remove_file(workunit_path(root.path(), "legacy_task").unwrap()).unwrap();
    assert!(
        recover_workunit(root.path(), "legacy_task")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_CHECKPOINT_REQUIRED")
    );
    assert!(!workunit_path(root.path(), "legacy_task").unwrap().exists());
}

#[test]
fn proof_hashes_bind_regular_bytes_and_reject_missing_or_external_symlinked_artifacts() {
    let root = fixture();
    let mut manifest = load_workunit(root.path(), "task_test").unwrap();
    fs::write(root.path().join("proof.txt"), "original proof").unwrap();
    manifest.proof_results.push(WorkUnitProofResult {
        gate: "check".into(),
        status: "pass".into(),
        artifact_ref: Some("proof.txt".into()),
        evaluator_epoch: None,
        validation_epoch: None,
    });
    let original = proof_artifact_hashes(root.path(), &manifest).unwrap();
    fs::write(root.path().join("proof.txt"), "altered proof").unwrap();
    assert_ne!(
        proof_artifact_hashes(root.path(), &manifest).unwrap(),
        original
    );
    fs::remove_file(root.path().join("proof.txt")).unwrap();
    assert!(proof_artifact_hashes(root.path(), &manifest).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/dev/null", root.path().join("proof.txt")).unwrap();
        assert!(
            proof_artifact_hashes(root.path(), &manifest)
                .unwrap_err()
                .to_string()
                .contains("WORKUNIT_PROOF_UNVERIFIABLE")
        );
    }
}

#[test]
fn changed_proof_plan_invalidates_prior_results_without_claiming_new_success() {
    let root = fixture();
    set_proof_plan(root.path(), "task_test", &["old-check".into()]).unwrap();
    record_proof_result(root.path(), "task_test", "old-check", "pass", None).unwrap();
    let manifest = set_proof_plan(root.path(), "task_test", &["new-check".into()]).unwrap();
    assert!(manifest.proof_results.is_empty());
    assert!(
        !workunit_journal_status(root.path(), "task_test")
            .unwrap()
            .resumable
    );
}

#[test]
fn checkpoint_cannot_rebind_any_unbound_historical_pass_to_current_source() {
    for status in [
        WorkUnitStatus::Draft,
        WorkUnitStatus::Executing,
        WorkUnitStatus::Claimed,
        WorkUnitStatus::Verified,
    ] {
        let root = tempfile::tempdir().unwrap();
        crate::core::todo::initialize_todo_db(&root.path().join(".decapod/data")).unwrap();
        let manifest = WorkUnitManifest {
            task_id: "historical_task".into(),
            intent_ref: "intent:old-source".into(),
            spec_refs: vec![],
            state_refs: vec![],
            proof_plan: vec!["old-check".into()],
            proof_results: vec![WorkUnitProofResult {
                gate: "old-check".into(),
                status: "pass".into(),
                artifact_ref: Some("proof.txt".into()),
                evaluator_epoch: None,
                validation_epoch: None,
            }],
            validation_epoch: None,
            validation_record: None,
            status,
        };
        fs::write(root.path().join("proof.txt"), "old proof bytes").unwrap();
        publish_projection(root.path(), &manifest).unwrap();
        let error = checkpoint_workunit(
            root.path(),
            "historical_task",
            "new-source-checkpoint",
            None,
        )
        .unwrap_err();
        assert!(error.to_string().contains("WORKUNIT_CHECKPOINT_REQUIRED"));
        let records = journal_records(root.path(), "historical_task").unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].kind, "legacy_baseline");
        assert!(records[0].binding.is_none());
        assert!(records[0].proof_hashes.is_empty());
    }
}

#[test]
fn recording_another_gate_cannot_rehash_retained_passing_proof() {
    let root = fixture();
    let mut previous = load_workunit(root.path(), "task_test").unwrap();
    previous.proof_results.push(WorkUnitProofResult {
        gate: "gate-a".into(),
        status: "pass".into(),
        artifact_ref: Some("proof-a.txt".into()),
        evaluator_epoch: None,
        validation_epoch: None,
    });
    fs::write(root.path().join("proof-a.txt"), "original proof").unwrap();
    let old_hashes = proof_artifact_hashes(root.path(), &previous).unwrap();
    let mut current = previous.clone();
    current.proof_results.push(WorkUnitProofResult {
        gate: "gate-b".into(),
        status: "fail".into(),
        artifact_ref: None,
        evaluator_epoch: None,
        validation_epoch: None,
    });
    fs::write(root.path().join("proof-a.txt"), "changed proof").unwrap();
    let new_hashes = proof_artifact_hashes(root.path(), &current).unwrap();
    assert!(
        verify_retained_proof_hashes(
            &previous,
            &current,
            &old_hashes,
            &new_hashes,
            Some("gate-b")
        )
        .unwrap_err()
        .to_string()
        .contains("WORKUNIT_PROOF_CHANGED")
    );
    // Explicitly re-recording gate A is the only operation allowed to acquire
    // new A bytes (the caller separately verifies the current source binding).
    verify_retained_proof_hashes(
        &previous,
        &previous,
        &old_hashes,
        &new_hashes,
        Some("gate-a"),
    )
    .unwrap();
}

#[test]
fn shared_artifact_cannot_be_rebound_while_another_gate_retains_it() {
    let root = fixture();
    let mut previous = load_workunit(root.path(), "task_test").unwrap();
    for gate in ["gate-a", "gate-b"] {
        previous.proof_results.push(WorkUnitProofResult {
            gate: gate.into(),
            status: "pass".into(),
            artifact_ref: Some("shared-proof.txt".into()),
            evaluator_epoch: None,
            validation_epoch: None,
        });
    }
    fs::write(root.path().join("shared-proof.txt"), "original").unwrap();
    let old_hashes = proof_artifact_hashes(root.path(), &previous).unwrap();
    fs::write(root.path().join("shared-proof.txt"), "changed").unwrap();
    let new_hashes = proof_artifact_hashes(root.path(), &previous).unwrap();
    assert!(
        verify_retained_proof_hashes(
            &previous,
            &previous,
            &old_hashes,
            &new_hashes,
            Some("gate-b")
        )
        .unwrap_err()
        .to_string()
        .contains("WORKUNIT_PROOF_CHANGED")
    );
}

#[test]
fn indexed_task_subject_mismatch_is_corruption_not_missing_history() {
    let root = fixture();
    let data = root.path().join(".decapod/data");
    let conn = db::db_connect(&events::canonical_db_path(&data).to_string_lossy()).unwrap();
    conn.execute(
        "UPDATE events SET subject_id = 'other_task' WHERE stream = ?1",
        db::params![events::WORKUNIT],
    )
    .unwrap();
    let error = journal_records_on_conn(&conn, "other_task").unwrap_err();
    assert!(error.to_string().contains("WORKUNIT_JOURNAL_INVALID"));
}

#[test]
fn oversized_manifest_is_rejected_before_read_or_journal_commit() {
    let root = fixture();
    let mut manifest = load_workunit(root.path(), "task_test").unwrap();
    manifest
        .state_refs
        .push("x".repeat(MAX_MANIFEST_BYTES as usize));
    assert!(
        write_workunit_checked(root.path(), &manifest, "oversized", 1)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_JOURNAL_CAPACITY")
    );
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 1);
    let path = workunit_path(root.path(), "task_test").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_MANIFEST_BYTES + 1)
        .unwrap();
    assert!(
        load_workunit_projection(root.path(), "task_test")
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROJECTION_INVALID")
    );
}

pub(crate) fn accepted_execution_fixture() -> tempfile::TempDir {
    use crate::core::trajectory::{self, TrajectoryInit};
    use crate::plan_governance::{self, InitPlanInput, PlanPatch, PlanState, ScopeConstraints};
    let root = fixture();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "fixture git failed: {args:?}");
    };
    git(&["init", "-b", "work"]);
    git(&["config", "user.name", "Workunit Test"]);
    git(&["config", "user.email", "workunit@example.invalid"]);
    fs::create_dir_all(root.path().join("src")).unwrap();
    fs::write(root.path().join("src/app.rs"), "fn main() {}\n").unwrap();
    fs::write(root.path().join(".gitignore"), ".decapod/data/\n").unwrap();
    plan_governance::init_plan(
        root.path(),
        InitPlanInput {
            title: "Continue accepted work".into(),
            intent: "Preserve approved scope".into(),
            todo_ids: vec!["task_test".into()],
            proof_hooks: vec!["source test".into()],
            unknowns: vec![],
            human_questions: vec![],
            stop_conditions: vec![],
            unresolved_contradictions: vec![],
            deferred_questions: vec![],
            constraints: ScopeConstraints::default(),
            phases: vec![],
        },
    )
    .unwrap();
    plan_governance::patch_plan(
        root.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    trajectory::init_trajectory(
        root.path(),
        TrajectoryInit {
            run_id: "run_test".into(),
            task_id: Some("task_test".into()),
            intent_id: Some("intent:test".into()),
            original_intent: "Preserve approved scope".into(),
            derived_intent: "Preserve approved scope".into(),
            active_boundaries: vec!["no publication".into()],
            repo_scope: vec!["src".into()],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    let store = root.path().join(".decapod/data");
    crate::core::todo::initialize_todo_db(&store).unwrap();
    let conn = db::db_connect(&crate::core::todo::todo_db_path(&store).to_string_lossy()).unwrap();
    conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,assigned_to,lease_expires_at,lease_generation,lease_lifecycle,intent_anchor,revision) VALUES(?1,'fixture','Execution','open','1Z','1Z',?2,'repo',?3,?4,1,'claimed','intent:test',1)",
        db::params!["task_test", root.path().to_string_lossy().as_ref(), crate::current_agent_id(), format!("{}Z", time::OffsetDateTime::now_utc().unix_timestamp()+3600)]).unwrap();
    drop(conn);
    git(&["add", "."]);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "workunit fixture",
    ]);
    root
}

#[test]
fn current_checkpoint_resume_rejects_source_drift_without_advancing_journal() {
    let root = accepted_execution_fixture();
    let checkpoint = checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(1)).unwrap();
    assert!(checkpoint.resumable);
    fs::write(root.path().join("src/app.rs"), "fn main() { panic!(); }\n").unwrap();
    let error =
        resume_workunit(root.path(), "task_test", "resume", checkpoint.generation).unwrap_err();
    assert!(error.to_string().contains("EXECUTION_STATE_CHANGED"));
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 2);
    assert!(
        !workunit_journal_status(root.path(), "task_test")
            .unwrap()
            .resumable
    );
}

#[test]
fn checkpoint_and_resume_retries_preserve_unknown_valid_projection() {
    for resume in [false, true] {
        let root = accepted_execution_fixture();
        checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(1)).unwrap();
        if resume {
            resume_workunit(root.path(), "task_test", "resume", Some(2)).unwrap();
        }
        let mut divergent = load_workunit(root.path(), "task_test").unwrap();
        divergent.state_refs.push("state:unrecognized".into());
        publish_projection(root.path(), &divergent).unwrap();
        let error = if resume {
            resume_workunit(root.path(), "task_test", "resume", Some(2)).unwrap_err()
        } else {
            checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(1)).unwrap_err()
        };
        assert!(error.to_string().contains("WORKUNIT_RECOVERY_REQUIRED"));
        assert_eq!(
            load_workunit_projection(root.path(), "task_test").unwrap(),
            divergent
        );
        assert!(
            recover_workunit(root.path(), "task_test")
                .unwrap_err()
                .to_string()
                .contains("WORKUNIT_PROJECTION_CONFLICT")
        );
    }
}

#[test]
fn bound_declared_artifacts_are_resumable_without_granting_verified_status() {
    let root = accepted_execution_fixture();
    set_proof_plan(root.path(), "task_test", &["gate-a".into()]).unwrap();
    checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(2)).unwrap();
    let artifact = ".decapod/data/proof-a.txt";
    fs::write(root.path().join(artifact), "fresh proof").unwrap();
    record_proof_result(
        root.path(),
        "task_test",
        "gate-a",
        "pass",
        Some(artifact.into()),
    )
    .unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Executing).unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Claimed).unwrap();
    assert!(transition_status(root.path(), "task_test", WorkUnitStatus::Verified).is_err());
    assert!(
        workunit_journal_status(root.path(), "task_test")
            .unwrap()
            .resumable
    );
    fs::remove_file(workunit_path(root.path(), "task_test").unwrap()).unwrap();
    let recovered = recover_workunit(root.path(), "task_test").unwrap();
    assert!(recovered.resumable);
    let resumed = resume_workunit(
        root.path(),
        "task_test",
        "resume-verified",
        recovered.generation,
    )
    .unwrap();
    assert!(resumed.resumable);
    assert_eq!(
        load_workunit(root.path(), "task_test").unwrap().status,
        WorkUnitStatus::Claimed
    );
    fs::write(root.path().join(artifact), "altered proof").unwrap();
    assert!(
        record_proof_result(root.path(), "task_test", "unrelated", "fail", None)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROOF_CHANGED")
    );
    fs::remove_file(workunit_path(root.path(), "task_test").unwrap()).unwrap();
    let recovered = recover_workunit(root.path(), "task_test").unwrap();
    assert!(!recovered.resumable);
    assert!(
        recovered
            .resume_blocker
            .as_deref()
            .unwrap()
            .contains("WORKUNIT_PROOF_CHANGED")
    );
    let manifest = load_workunit(root.path(), "task_test").unwrap();
    assert_eq!(manifest.status, WorkUnitStatus::Claimed);
    assert!(validate_verified_manifest(root.path(), &manifest).is_err());
}

#[test]
fn checkpoint_refuses_workunit_intent_unrelated_to_authoritative_task() {
    let root = accepted_execution_fixture();
    let records = journal_records(root.path(), "task_test").unwrap();
    let mut manifest = records.last().unwrap().manifest.clone();
    manifest.intent_ref = "intent:unrelated".into();
    // Deliberately construct a historical snapshot to test explicit adoption.
    let record = append_snapshot(
        root.path(),
        &manifest,
        "legacy-change",
        "mutation",
        1,
        None,
        Default::default(),
    )
    .unwrap();
    publish_projection(root.path(), &record.manifest).unwrap();
    assert!(
        checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(2))
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_INTENT_CONFLICT")
    );
}

#[test]
fn resume_fences_changed_authoritative_task_lease() {
    let root = accepted_execution_fixture();
    checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(1)).unwrap();
    let conn = db::db_connect(
        &crate::core::todo::todo_db_path(&root.path().join(".decapod/data")).to_string_lossy(),
    )
    .unwrap();
    conn.execute(
        "UPDATE tasks SET lease_generation = lease_generation + 1 WHERE id = 'task_test'",
        [],
    )
    .unwrap();
    drop(conn);
    assert!(
        resume_workunit(root.path(), "task_test", "resume", Some(2))
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_STATE_CHANGED")
    );
    assert_eq!(journal_records(root.path(), "task_test").unwrap().len(), 2);
}

#[test]
fn lease_renewal_exposes_custody_subcode_and_workunit_checkpoint_refreshes_without_changing_head() {
    let root = accepted_execution_fixture();
    let head_before = String::from_utf8(
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let data = root.path().join(".decapod/data");
    // Uncheckpointed completed sibling task must not affect `task_test`'s binding
    // and must retain its original completion state across active checkpoint refresh.
    let conn = db::db_connect(&crate::core::todo::todo_db_path(&data).to_string_lossy()).unwrap();
    conn.execute(
        "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,completed_at,dir_path,scope,intent_anchor,revision)
         VALUES('secu_old','old001','Old completed task','done','1Z','2Z','2026-01-01T00:00:00Z',?1,'repo','intent:old',3)",
        db::params![root.path().to_string_lossy().as_ref()],
    )
    .unwrap();
    drop(conn);

    checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(1)).unwrap();
    crate::core::todo::with_task_journal(
        &crate::core::broker::DbBroker::new(&data),
        &crate::core::todo::todo_db_path(&data),
        &crate::current_agent_id(),
        Some("task_test"),
        "test.renew_lease",
        crate::core::todo::TaskJournalSelection::Ids(vec!["task_test".into()]),
        |conn| {
            conn.execute(
                "UPDATE tasks SET lease_generation = lease_generation + 1, revision = revision + 1 WHERE id = 'task_test'",
                [],
            )?;
            Ok(())
        },
    )
    .unwrap();

    let resume_err = resume_workunit(root.path(), "task_test", "resume-stale", Some(2))
        .unwrap_err()
        .to_string();
    assert!(
        resume_err.contains("EXECUTION_STATE_CHANGED"),
        "{resume_err}"
    );
    assert!(
        resume_err.contains("EXECUTION_TASK_CUSTODY_CHANGED"),
        "{resume_err}"
    );
    assert!(
        resume_err.contains("decapod govern workunit checkpoint"),
        "{resume_err}"
    );

    let refreshed =
        checkpoint_workunit(root.path(), "task_test", "refresh-after-renew", Some(2)).unwrap();
    assert!(refreshed.resumable);
    resume_workunit(root.path(), "task_test", "resume-fresh", Some(3)).unwrap();
    assert!(
        capture_validation_subject(root.path(), "task_test")
            .unwrap()
            .is_some()
    );

    let head_after = String::from_utf8(
        std::process::Command::new("git")
            .current_dir(root.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(head_after, head_before);

    let conn = db::db_connect(&crate::core::todo::todo_db_path(&data).to_string_lossy()).unwrap();
    let (old_status, old_completed_at): (String, Option<String>) = conn
        .query_row(
            "SELECT status, completed_at FROM tasks WHERE id = 'secu_old'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(old_status, "done");
    assert_eq!(old_completed_at.as_deref(), Some("2026-01-01T00:00:00Z"));
}

#[test]
fn newly_failed_declaration_stays_claimed_without_authoritative_proof() {
    let root = accepted_execution_fixture();
    set_proof_plan(root.path(), "task_test", &["gate-a".into()]).unwrap();
    checkpoint_workunit(root.path(), "task_test", "checkpoint", Some(2)).unwrap();
    let artifact = ".decapod/data/proof-a.txt";
    fs::write(root.path().join(artifact), "fresh proof").unwrap();
    record_proof_result(
        root.path(),
        "task_test",
        "gate-a",
        "pass",
        Some(artifact.into()),
    )
    .unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Executing).unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Claimed).unwrap();
    assert!(transition_status(root.path(), "task_test", WorkUnitStatus::Verified).is_err());
    let failed = record_proof_result(root.path(), "task_test", "gate-a", "fail", None).unwrap();
    assert_eq!(failed.status, WorkUnitStatus::Claimed);
    assert!(transition_status(root.path(), "task_test", WorkUnitStatus::Verified).is_err());
}

#[test]
fn proof_reads_deduplicate_and_enforce_total_count_and_deadline_budgets() {
    let root = fixture();
    let mut manifest = load_workunit(root.path(), "task_test").unwrap();
    let proof = |gate: &str, artifact: &str| WorkUnitProofResult {
        gate: gate.into(),
        status: "pass".into(),
        artifact_ref: Some(artifact.into()),
        evaluator_epoch: None,
        validation_epoch: None,
    };
    fs::write(root.path().join("first.txt"), "one").unwrap();
    fs::write(root.path().join("second.txt"), "two").unwrap();
    manifest.proof_results = vec![proof("a", "first.txt"), proof("b", "first.txt")];
    let timeout = std::time::Duration::from_secs(5);
    let hashes =
        proof_artifact_hashes_with_limits(root.path(), &manifest, 1, 3, 3, timeout).unwrap();
    assert_eq!(hashes.len(), 1, "shared reference is read only once");
    assert!(
        proof_artifact_hashes_with_limits(
            root.path(),
            &manifest,
            1,
            3,
            3,
            std::time::Duration::ZERO
        )
        .unwrap_err()
        .to_string()
        .contains("WORKUNIT_PROOF_LIMIT")
    );
    manifest.proof_results[1] = proof("b", "second.txt");
    assert!(
        proof_artifact_hashes_with_limits(root.path(), &manifest, 1, 3, 6, timeout)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROOF_LIMIT")
    );
    assert!(
        proof_artifact_hashes_with_limits(root.path(), &manifest, 2, 3, 5, timeout)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROOF_LIMIT")
    );
    assert!(
        proof_artifact_hashes_with_limits(root.path(), &manifest, 2, 2, 6, timeout)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROOF_UNVERIFIABLE")
    );
}

#[cfg(unix)]
#[test]
fn proof_opener_refuses_symlinked_ancestors_outside_pinned_root() {
    let root = fixture();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("proof.txt"), "outside proof").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("artifact-dir")).unwrap();
    let mut manifest = load_workunit(root.path(), "task_test").unwrap();
    manifest.proof_results.push(WorkUnitProofResult {
        gate: "check".into(),
        status: "pass".into(),
        artifact_ref: Some("artifact-dir/proof.txt".into()),
        evaluator_epoch: None,
        validation_epoch: None,
    });
    assert!(
        proof_artifact_hashes(root.path(), &manifest)
            .unwrap_err()
            .to_string()
            .contains("WORKUNIT_PROOF_UNVERIFIABLE")
    );
}

#[test]
fn bare_or_partial_runtime_is_rejected_before_creating_workunit_state() {
    let bare = tempfile::tempdir().unwrap();
    let error = init_workunit(bare.path(), "task_test", "intent:test").unwrap_err();
    assert!(error.to_string().contains("WORKUNIT_RUNTIME_UNINITIALIZED"));
    assert!(error.to_string().contains("decapod init"));
    assert!(!bare.path().join(".decapod").exists());

    let partial = tempfile::tempdir().unwrap();
    let data = partial.path().join(".decapod/data");
    fs::create_dir_all(&data).unwrap();
    let path = events::canonical_db_path(&data);
    let conn = db::db_connect(&path.to_string_lossy()).unwrap();
    events::ensure_tables(&conn).unwrap();
    drop(conn);
    let original = fs::read(&path).unwrap();
    let error = init_workunit(partial.path(), "task_test", "intent:test").unwrap_err();
    assert!(error.to_string().contains("WORKUNIT_RUNTIME_UNINITIALIZED"));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(!workunits_dir(partial.path()).exists());
    let conn = db::db_connect_for_validate(&path.to_string_lossy()).unwrap();
    assert!(!conn.has_table("risk_zones").unwrap());
    assert!(!conn.has_table("agents").unwrap());
    assert!(
        journal_records_on_conn(&conn, "task_test")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn terminal_journal_retains_declared_obligations_without_minting_verified_proof() {
    let root = accepted_execution_fixture();
    set_proof_plan(root.path(), "task_test", &["source-check".into()]).unwrap();
    checkpoint_workunit(root.path(), "task_test", "terminal-checkpoint", Some(2)).unwrap();
    let artifact = ".decapod/data/terminal-proof.txt";
    fs::write(root.path().join(artifact), "observed source check output").unwrap();
    record_proof_result(
        root.path(),
        "task_test",
        "source-check",
        "pass",
        Some(artifact.into()),
    )
    .unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Executing).unwrap();
    transition_status(root.path(), "task_test", WorkUnitStatus::Claimed).unwrap();
    assert!(transition_status(root.path(), "task_test", WorkUnitStatus::Verified).is_err());
    let observed = crate::core::validation_rules::load_terminal_workunit(root.path(), "task_test")
        .unwrap()
        .unwrap();
    assert_eq!(observed.status, WorkUnitStatus::Claimed);
    assert!(
        observed.validation_epoch.is_none(),
        "an execution checkpoint alone cannot mint a validation epoch"
    );
    assert!(observed.proof_results[0].validation_epoch.is_none());
    // Current execution and file custody can be resumed; the declaration is
    // still unproven. Changed bytes cannot be resurrected by recovery.
    fs::write(root.path().join(artifact), "changed output").unwrap();
    assert!(
        crate::core::validation_rules::load_terminal_workunit(root.path(), "task_test").is_err()
    );
    fs::remove_file(workunit_path(root.path(), "task_test").unwrap()).unwrap();
    assert!(
        crate::core::validation_rules::load_terminal_workunit(root.path(), "task_test").is_err()
    );
}

#[test]
fn linked_git_worktree_uses_initialized_main_repo_runtime_and_rejects_uninitialized_parent() {
    let parent = tempfile::tempdir().unwrap();
    let run_git = |cwd: &Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(parent.path(), &["init", "-b", "main"]);
    run_git(parent.path(), &["config", "user.name", "Test"]);
    run_git(parent.path(), &["config", "user.email", "test@example.com"]);
    fs::write(parent.path().join("README.md"), "# test\n").unwrap();
    run_git(parent.path(), &["add", "README.md"]);
    run_git(parent.path(), &["commit", "-m", "initial"]);

    let worktree = parent.path().join(".decapod/workspaces/wt-test");
    fs::create_dir_all(worktree.parent().unwrap()).unwrap();
    run_git(
        parent.path(),
        &[
            "worktree",
            "add",
            "-b",
            "agent/test/task_wt-branch",
            worktree.to_str().unwrap(),
            "main",
        ],
    );
    assert!(worktree.join(".git").is_file());

    // Parent runtime not initialized yet -> worktree mutation must fail closed.
    let err = init_workunit(&worktree, "task_wt", "intent:wt").unwrap_err();
    assert!(err.to_string().contains("WORKUNIT_RUNTIME_UNINITIALIZED"));
    assert!(!worktree.join(".decapod/data/decapod.db").exists());

    // Initialize parent runtime -> worktree mutation must use parent policy/journal DB
    // while keeping projection under the worktree's ignored .decapod/data/workunits/.
    crate::core::todo::initialize_todo_db(&parent.path().join(".decapod/data")).unwrap();
    let initialized = init_workunit(&worktree, "task_wt", "intent:wt").unwrap();
    assert_eq!(initialized.task_id, "task_wt");
    set_proof_plan(&worktree, "task_wt", &["docs-proof".to_string()]).unwrap();
    let status = workunit_journal_status(&worktree, "task_wt").unwrap();
    assert_eq!(status.generation, Some(2));
    assert_eq!(status.projection_state, "current");
    assert!(workunit_path(&worktree, "task_wt").unwrap().is_file());
    assert!(
        !worktree.join(".decapod/data/decapod.db").exists(),
        "linked worktree must not create an events-only local decapod.db"
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn verified_append_and_idempotent_replay_fence_changed_task_custody_in_transaction() {
    let (_temp, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let before = journal_records(&root, task).unwrap();
    let previous = before.last().unwrap().clone();
    let data = root.join(".decapod/data");
    crate::core::todo::with_task_journal(
        &crate::core::broker::DbBroker::new(&data),
        &crate::core::todo::todo_db_path(&data),
        &crate::current_agent_id(), Some(task), "test.transfer_custody",
        crate::core::todo::TaskJournalSelection::Ids(vec![task.into()]),
        |conn| {
            conn.execute("UPDATE tasks SET lease_generation=lease_generation+1, revision=revision+1 WHERE id=?1", db::params![task])?;
            Ok(())
        },
    ).unwrap();
    for replay in [false, true] {
        let error = append_snapshot(
            &root,
            &previous.manifest,
            if replay {
                &previous.operation_id
            } else {
                "after-custody-change"
            },
            &previous.kind,
            if replay {
                previous.generation - 1
            } else {
                previous.generation
            },
            previous.binding.clone(),
            previous.proof_hashes.clone(),
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("VALIDATION_HISTORY_TASK_STALE"),
            "{error}"
        );
        assert_eq!(journal_records(&root, task).unwrap().len(), before.len());
    }
    assert!(validate_verified_manifest(&root, &previous.manifest).is_err());
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn separately_initialized_workspace_cannot_replay_main_store_verified_authority() {
    let (temp, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let previous = journal_records(&root, task).unwrap().pop().unwrap();
    let workspace = temp.path().join("split-workspace");
    let output = std::process::Command::new("git")
        .current_dir(&root)
        .args(["worktree", "add", "-b", "split-workunit-authority"])
        .arg(&workspace)
        .arg("HEAD")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    crate::core::todo::initialize_todo_db(&workspace.join(".decapod/data")).unwrap();
    // Compatibility import preserves this claimed history; it grants no current
    // custody or producer authority in the independently initialized runtime.
    write_workunit(&workspace, &previous.manifest).unwrap();
    assert!(!workunit_journal_status(&workspace, task).unwrap().resumable);
    let local = journal_records(&workspace, task).unwrap().pop().unwrap();
    let error = append_snapshot(
        &workspace,
        &previous.manifest,
        "cross-store-verified",
        "mutation",
        local.generation,
        previous.binding,
        previous.proof_hashes,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED"),
        "{error}"
    );
    assert_eq!(journal_records(&workspace, task).unwrap().len(), 1);
    assert!(validate_verified_manifest(&workspace, &previous.manifest).is_err());
    assert!(error.to_string().contains("claim a fresh task"), "{error}");
    assert!(error.to_string().contains("does not migrate"), "{error}");
    let custody =
        crate::core::todo::capture_validation_binding(&root.join(".decapod/data"), task).unwrap();
    let subject = WorkUnitValidationSubject {
        contract_digest: validation_contract_digest(&local.manifest).unwrap(),
        manifest_digest: local.manifest_hash,
        generation: local.generation,
    };
    let error = invalidate_current_validation(&workspace, &custody, &subject).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED"),
        "{error}"
    );
    assert_eq!(journal_records(&workspace, task).unwrap().len(), 1);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn prepared_snapshot_cannot_retain_verified_authority_across_a_downgrade() {
    let (_temp, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let before = workunit_journal_status(&root, task).unwrap();
    let original = load_workunit(&root, task).unwrap();
    assert!(original.validation_record.is_some());
    let mut prepared = original.clone();
    prepared.status = WorkUnitStatus::Claimed;
    let error = write_workunit_checked(
        &root,
        &prepared,
        "retain-proof-across-downgrade",
        before
            .generation
            .expect("verified fixture journal generation"),
    )
    .expect_err("a prepared status edit must use the owned downgrade operation");
    assert!(
        error
            .to_string()
            .contains("WORKUNIT_DOMAIN_TRANSITION_REQUIRED"),
        "{error}"
    );
    assert_eq!(workunit_journal_status(&root, task).unwrap(), before);
    assert_eq!(load_workunit(&root, task).unwrap(), original);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn validation_withdrawal_fences_journal_generation_and_task_custody() {
    let (_temp, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let data = root.join(".decapod/data");
    let custody = crate::core::todo::capture_validation_binding(&data, task).unwrap();
    let original = capture_validation_subject(&root, task).unwrap().unwrap();
    checkpoint_workunit(&root, task, "advance-before-validator-finishes", None).unwrap();
    let count = journal_records(&root, task).unwrap().len();
    let error = invalidate_current_validation(&root, &custody, &original).unwrap_err();
    assert!(
        error.to_string().contains("WORKUNIT_GENERATION_CONFLICT"),
        "{error}"
    );
    assert_eq!(journal_records(&root, task).unwrap().len(), count);
    let current = capture_validation_subject(&root, task).unwrap().unwrap();
    crate::core::todo::with_task_journal(
        &crate::core::broker::DbBroker::new(&data),
        &crate::core::todo::todo_db_path(&data),
        &crate::current_agent_id(), Some(task), "test.renew-before-validation-withdrawal",
        crate::core::todo::TaskJournalSelection::Ids(vec![task.into()]),
        |conn| {
            conn.execute("UPDATE tasks SET lease_generation=lease_generation+1, revision=revision+1 WHERE id=?1", db::params![task])?;
            Ok(())
        },
    ).unwrap();
    let error = invalidate_current_validation(&root, &custody, &current).unwrap_err();
    assert!(
        error.to_string().contains("VALIDATION_HISTORY_TASK_STALE"),
        "{error}"
    );
    assert_eq!(journal_records(&root, task).unwrap().len(), count);
    assert_eq!(
        load_workunit(&root, task).unwrap().status,
        WorkUnitStatus::Verified
    );
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn split_store_inspection_and_explicit_convergence_retain_not_proven_audit_history() {
    let (temp, root, task) =
        crate::core::validation_history::workunit_observation_tests::verified_fixture();
    let previous = journal_records(&root, task).unwrap().pop().unwrap();
    let workspace = temp.path().join("split-converge-workspace");
    let output = std::process::Command::new("git")
        .current_dir(&root)
        .args(["worktree", "add", "-b", "split-converge-branch"])
        .arg(&workspace)
        .arg("HEAD")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    crate::core::todo::initialize_todo_db(&workspace.join(".decapod/data")).unwrap();

    // Local split-store record with self-declared sha256:abc and another locally-claimed VERIFIED projection.
    let split_task = "bugs_split_local";
    let mut local_declared = WorkUnitManifest {
        task_id: split_task.into(),
        intent_ref: "intent:split-local".into(),
        spec_refs: vec![".decapod/managed/specs/INTENT.md".into()],
        state_refs: vec![],
        proof_plan: vec!["validate_passes".into()],
        proof_results: vec![WorkUnitProofResult {
            gate: "validate_passes".into(),
            status: "pass".into(),
            artifact_ref: Some("sha256:abc".into()),
            evaluator_epoch: None,
            validation_epoch: None,
        }],
        validation_epoch: None,
        validation_record: None,
        status: WorkUnitStatus::Verified,
    };
    write_workunit(&workspace, &local_declared).unwrap();
    local_declared.status = WorkUnitStatus::Claimed;

    // Also preserve main-store manifest written into split workspace.
    write_workunit(&workspace, &previous.manifest).unwrap();

    let status = workunit_journal_status(&workspace, split_task).unwrap();
    assert!(status.split_store);
    assert!(!status.atomic_domain_supported);
    assert!(!status.resumable);
    assert_eq!(status.proof_status, "not_proven");
    assert!(
        status
            .resume_blocker
            .as_deref()
            .is_some_and(|b| b.contains("WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED")),
        "{status:?}"
    );
    assert_eq!(status.audit_records.len(), 1);
    assert_eq!(status.audit_records[0].proof_status, "not_proven");
    assert_eq!(
        status.audit_records[0].classification,
        "WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED"
    );

    let verify_err = validate_verified_manifest(&workspace, &previous.manifest).unwrap_err();
    assert!(
        verify_err
            .to_string()
            .contains("WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED"),
        "{verify_err}"
    );
    let transition_err =
        transition_status(&workspace, split_task, WorkUnitStatus::Verified).unwrap_err();
    assert!(
        transition_err
            .to_string()
            .contains("WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED"),
        "{transition_err}"
    );

    let dry = converge_split_workunit_store(&workspace, None, true).unwrap();
    assert!(dry.dry_run);
    assert!(dry.split_store);
    assert!(!dry.atomic_domain_supported);
    assert_eq!(dry.proof_status, "not_proven");
    assert_eq!(dry.audit_records.len(), 2);
    assert!(workspace.join(".decapod/data/decapod.db").exists());

    let converged = converge_split_workunit_store(&workspace, None, false).unwrap();
    assert!(!converged.dry_run);
    assert!(!converged.split_store);
    assert!(converged.atomic_domain_supported);
    assert_eq!(converged.proof_status, "not_proven");
    assert_eq!(converged.audit_records.len(), 2);
    assert!(
        converged
            .archive_dir
            .as_ref()
            .unwrap()
            .join("audit.json")
            .is_file()
    );
    assert!(!workspace.join(".decapod/data/decapod.db").exists());

    // Unattested split_task must not be imported into canonical store or remain as active VERIFIED projection.
    assert!(load_workunit(&workspace, split_task).is_err());
    assert!(journal_records(&root, split_task).unwrap().is_empty());

    // Archived historical split-store record remains inspectable as not_proven audit history.
    let after = workunit_journal_status(&workspace, split_task).unwrap();
    assert!(!after.split_store);
    assert!(after.atomic_domain_supported);
    assert!(!after.resumable);
    assert_eq!(after.proof_status, "not_proven");
    assert_eq!(after.projection_state, "split_audit_archived");
    assert_eq!(after.audit_records.len(), 1);
    assert_eq!(after.audit_records[0].proof_status, "not_proven");

    // Workspace converged to the canonical store without cross-domain proof inheritance;
    // canonical task on main store remains valid and proven in its bound workspace.
    let ws_main = workunit_journal_status(&workspace, task).unwrap();
    assert!(!ws_main.split_store);
    assert!(ws_main.atomic_domain_supported);
    let main_after = workunit_journal_status(&root, task).unwrap();
    assert!(!main_after.split_store);
    assert!(main_after.atomic_domain_supported);
    assert_eq!(main_after.proof_status, "proven");
    assert!(main_after.resumable);
    validate_verified_manifest(&root, &previous.manifest).unwrap();
}

#[test]
fn checkpoint_workunit_after_source_or_custody_drift_invalidates_stale_pass_instead_of_deadlocking()
{
    let root = accepted_execution_fixture();
    set_proof_plan(root.path(), "task_test", &["gate-a".into()]).unwrap();
    checkpoint_workunit(root.path(), "task_test", "ckpt-tree-x", Some(2)).unwrap();

    let artifact = ".decapod/data/proof-a.txt";
    fs::write(root.path().join(artifact), "tree X proof").unwrap();
    record_proof_result(
        root.path(),
        "task_test",
        "gate-a",
        "pass",
        Some(artifact.into()),
    )
    .unwrap();
    let passed = workunit_journal_status(root.path(), "task_test").unwrap();
    assert!(passed.resumable);
    assert_eq!(passed.proof_status, "not_proven");
    assert_eq!(
        load_workunit(root.path(), "task_test")
            .unwrap()
            .proof_results
            .len(),
        1
    );

    // Source changes and task lease custody advances to a replacement owner.
    fs::write(
        root.path().join("src/app.rs"),
        "fn main() { println!(\"repaired\"); }\n",
    )
    .unwrap();
    let data = root.path().join(".decapod/data");
    let conn = db::db_connect(&crate::core::todo::todo_db_path(&data).to_string_lossy()).unwrap();
    conn.execute(
        "UPDATE tasks SET lease_generation = lease_generation + 1, revision = revision + 1 WHERE id = 'task_test'",
        [],
    )
    .unwrap();
    drop(conn);

    // Resuming old tree X checkpoint must fail closed.
    let resume_err = resume_workunit(
        root.path(),
        "task_test",
        "resume-stale",
        Some(passed.generation.unwrap()),
    )
    .unwrap_err()
    .to_string();
    assert!(
        resume_err.contains("EXECUTION_STATE_CHANGED"),
        "expected EXECUTION_STATE_CHANGED, got: {resume_err}"
    );

    // Re-checkpointing after drift must NOT deadlock on the stale passing proof; it must
    // capture the new tree/custody binding while stripping stale proof results.
    let refreshed = checkpoint_workunit(root.path(), "task_test", "ckpt-tree-y", None).unwrap();
    assert!(refreshed.resumable, "{refreshed:?}");
    assert_eq!(refreshed.proof_status, "not_proven");
    let manifest = load_workunit(root.path(), "task_test").unwrap();
    assert!(
        manifest.proof_results.is_empty(),
        "stale tree X passing proof must be stripped on drifted checkpoint: {manifest:?}"
    );
}
