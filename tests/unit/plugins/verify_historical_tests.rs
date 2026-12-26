use super::*;
use crate::core::db::{Connection, params};
use crate::core::readiness_evidence::MaterialIdentity;
use crate::core::store::StoreKind;
use tempfile::TempDir;

const ID: &str = "code_historical_completion";

struct Fixture {
    _temp: TempDir,
    repo: PathBuf,
    store: Store,
    proof: HistoricalValidationProof,
    integration: IntegrationWitness,
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Historical Test",
            "-c",
            "user.email=history@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn connection<T>(store: &Store, f: impl FnOnce(&Connection) -> T) -> T {
    DbBroker::new(&store.root)
        .with_conn(
            &todo::todo_db_path(&store.root),
            "test",
            None,
            "test.history.read",
            |conn| Ok(f(conn)),
        )
        .unwrap()
}

fn fixture() -> Fixture {
    fixture_with_scope("", "9999999999Z")
}

fn fixture_with_scope(scope: &str, lease_expires_at: &str) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "--initial-branch=master"]);
    git(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/historical.git",
        ],
    );
    fs::create_dir(repo.join(".decapod")).unwrap();
    let mut cfg = crate::cli::DecapodProjectConfig::default();
    cfg.repo.set_backend(crate::cli::BackendType::Sqlite);
    fs::write(
        repo.join(".decapod/config.toml"),
        toml::to_string(&cfg).unwrap(),
    )
    .unwrap();
    fs::write(repo.join("tracked.txt"), "accepted base").unwrap();
    git(&repo, &["add", "tracked.txt", ".decapod/config.toml"]);
    git(&repo, &["commit", "-m", "accepted base"]);
    let base = git(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("tracked.txt"), "validated candidate").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-m", "validated candidate"]);
    let candidate = git(&repo, &["rev-parse", "HEAD"]);
    let store = Store {
        kind: StoreKind::Repo,
        root: temp.path().join("store"),
    };
    todo::initialize_todo_db(&store.root).unwrap();
    connection(&store, |conn| {
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,
                owner,assigned_to,assigned_at,lease_expires_at,lease_generation,lease_lifecycle,
                intent_anchor,one_shot,revision)
             VALUES(?1,'history-fixture','Original governed task','in_progress','1Z','1Z','.',
                ?3,?2,?2,'1Z',?4,2,'claimed','intent:original',1,7)",
            params![ID, crate::current_agent_id(), scope, lease_expires_at],
        )
        .unwrap();
    });
    todo::task_journal_checkpoint(&store.root, None).unwrap();
    let binding = todo::capture_validation_binding_at(&store.root, ID, "2Z").unwrap();
    let epoch = active_validation_epoch(&repo).unwrap();
    let digest = format!("sha256:{}", "a".repeat(64));
    let material = MaterialIdentity {
        repository: "example/historical".into(),
        work_branch: "agent/test/history".into(),
        head_revision: candidate.clone(),
        base_branch: "master".into(),
        accepted_base_revision: base.clone(),
        history_digest: digest.clone(),
        tree_digest: digest.clone(),
        configuration_digest: digest.clone(),
        workflow_digest: digest.clone(),
        toolchain_digest: digest.clone(),
        candidate_digest: digest,
    };
    let proof = DbBroker::new(&store.root)
        .with_transaction(
            &todo::todo_db_path(&store.root),
            "test",
            None,
            "test.history.fixture",
            |conn| {
                validation_history::test_fixture::persist(
                    conn,
                    &store.root,
                    material,
                    binding,
                    epoch,
                )
            },
        )
        .unwrap();
    let integration = IntegrationWitness {
        candidate_sha: candidate.clone(),
        accepted_sha: candidate.clone(),
        integration_sha: candidate,
        accepted_base: base,
        mode: "ancestor".into(),
        repository: "example/historical".into(),
        base_branch: "master".into(),
    };
    Fixture {
        _temp: temp,
        repo,
        store,
        proof,
        integration,
    }
}

fn target(fixture: &Fixture) -> VerifyTarget {
    load_targets(&fixture.store, Some(ID)).unwrap().remove(0)
}

fn prepare(fixture: &Fixture) -> PreparedTodoVerification {
    // This is the production immutable-preparation boundary, after a remote
    // integration observation. The record itself uses the full production
    // verifier; no fake success boolean or current validation child is used.
    prepare_historical_completion_from_evidence(
        &fixture.store,
        &fixture.repo,
        target(fixture),
        fixture.proof.clone(),
        fixture.integration.clone(),
    )
    .unwrap()
}

#[derive(Debug, PartialEq, Eq)]
struct TransactionalEventSnapshot {
    stream: String,
    seq: i64,
    event_id: String,
    ts: String,
    subject_kind: Option<String>,
    subject_id: Option<String>,
    event_type: String,
    payload: String,
    actor: String,
}

fn transactional_events(fixture: &Fixture) -> Vec<TransactionalEventSnapshot> {
    // Broker audits record attempted operations and these observations. The
    // rollback contract preserves complete task and verification event rows.
    connection(&fixture.store, |conn| {
        let mut statement = conn
            .prepare(
                "SELECT stream,seq,event_id,ts,subject_kind,subject_id,event_type,payload,actor
                 FROM events WHERE stream IN (?1,?2) ORDER BY stream,seq,event_id",
            )
            .unwrap();
        statement
            .query_map([events::TODO, events::VERIFICATION], |row| {
                Ok(TransactionalEventSnapshot {
                    stream: row.get(0)?,
                    seq: row.get(1)?,
                    event_id: row.get(2)?,
                    ts: row.get(3)?,
                    subject_kind: row.get(4)?,
                    subject_id: row.get(5)?,
                    event_type: row.get(6)?,
                    payload: row.get(7)?,
                    actor: row.get(8)?,
                })
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    })
}

fn mutate(
    fixture: &Fixture,
    operation: &str,
    f: impl FnOnce(&Connection) -> Result<(), error::DecapodError>,
) {
    todo::with_task_journal(
        &DbBroker::new(&fixture.store.root),
        &todo::todo_db_path(&fixture.store.root),
        "decapod",
        None,
        operation,
        todo::TaskJournalSelection::Ids(vec![ID.into()]),
        |conn| {
            f(conn)?;
            append_verification_event_on_connection(
                conn,
                ID,
                operation,
                "2Z",
                serde_json::json!({}),
            )
        },
    )
    .unwrap();
}

fn claimed_done(fixture: &Fixture) {
    mutate(fixture, "todo.yield", |conn| {
        conn.execute(
            "UPDATE tasks SET assigned_to='',assigned_at=NULL,lease_expires_at=NULL,
            lease_lifecycle='yielded',revision=revision+1,updated_at='2Z' WHERE id=?1",
            [ID],
        )?;
        Ok(())
    });
    mutate(fixture, "task.done", |conn| {
        conn.execute("UPDATE tasks SET status='done',revision=revision+1,completed_at='2Z',updated_at='2Z' WHERE id=?1", [ID])?;
        Ok(())
    });
    mutate(fixture, "todo.proof.claimed", |conn| {
        conn.execute(
            "INSERT INTO task_verification(todo_id,proof_plan,last_verified_status,updated_at)
            VALUES(?1,'[\"validate_passes\"]','CLAIMED','2Z')",
            [ID],
        )?;
        Ok(())
    });
}

#[test]
fn historical_completion_commits_actual_task_cas_proof_and_journal_together() {
    let fixture = fixture();
    let spawns = validation_spawn_count();
    let prepared = prepare(&fixture);
    let result = todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).unwrap();
    assert_eq!(result["status"], "ok");
    let done = target(&fixture);
    assert_eq!(done.status, "done");
    assert_eq!(done.revision, 8);
    assert_eq!(done.proof_plan.as_deref(), Some("[\"validated_commit\"]"));
    let artifacts: VerificationArtifacts =
        serde_json::from_str(done.artifacts.as_ref().unwrap()).unwrap();
    assert_eq!(artifacts.task_revision, Some(8));
    assert_eq!(
        artifacts.historical_validation.unwrap().record_id,
        fixture.proof.record_id()
    );
    let result = verify_target(&done, &fixture.store.root, &fixture.repo, None).unwrap();
    assert_eq!(result.status, "pass", "{:?}", result.notes);
    assert_eq!(validation_spawn_count(), spawns);
}

#[test]
fn scoped_historical_completion_uses_recorded_custody_after_clock_expiry() {
    let _actor = todo::test_current_agent_id_guard("history-owner");
    let fixture = fixture_with_scope("ops:[todo.done]", "100Z");
    let live_error = crate::core::effective_grant::enforce_task_operation_if_delegated(
        &fixture.repo,
        &fixture.store.root,
        "todo.done",
        "history-owner",
        ID,
        None,
        &[],
    )
    .unwrap_err();
    assert!(
        live_error.to_string().contains("GRANT_LEASE_EXPIRED"),
        "{live_error}"
    );

    let prepared = prepare(&fixture);
    let result = todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).unwrap();
    assert_eq!(result["status"], "ok");
    assert_eq!(
        target(&fixture).last_verified_status.as_deref(),
        Some("pass")
    );
}

#[test]
fn scoped_historical_completion_still_enforces_the_allowed_operation() {
    let _actor = todo::test_current_agent_id_guard("history-owner");
    let fixture = fixture_with_scope("ops:[todo.get]", "100Z");
    let Err(error) = prepare_historical_completion_from_evidence(
        &fixture.store,
        &fixture.repo,
        target(&fixture),
        fixture.proof.clone(),
        fixture.integration.clone(),
    ) else {
        panic!("an expired historical binding must not override task policy");
    };
    assert!(matches!(
        error,
        error::DecapodError::MutationRejectedBeforeWrite(_)
    ));
    assert!(
        error.to_string().contains("GRANT_OPERATION_NOT_PERMITTED"),
        "{error}"
    );
    assert_eq!(target(&fixture).status, "in_progress");
}

#[test]
fn done_task_with_original_active_custody_can_capture_a_fresh_validation_binding() {
    let fixture = fixture();
    let prepared = prepare(&fixture);
    todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).unwrap();
    let binding = todo::capture_validation_binding(&fixture.store.root, ID).unwrap();
    assert_eq!(binding.status, "done");
    assert_eq!(binding.revision, 8);
    assert_eq!(binding.assignee, fixture.proof.task_binding().assignee);
    assert_eq!(
        binding.lease_generation,
        fixture.proof.task_binding().lease_generation
    );
    connection(&fixture.store, |conn| {
        todo::check_validation_binding_on_conn(conn, &binding, false).unwrap();
    });
    mutate(&fixture, "todo.session.cleanup", |conn| {
        conn.execute(
            "UPDATE tasks SET assigned_to='',assigned_at=NULL,lease_expires_at=NULL,
            lease_lifecycle='released',revision=revision+1,updated_at='3Z' WHERE id=?1",
            [ID],
        )?;
        Ok(())
    });
    assert!(
        todo::capture_validation_binding(&fixture.store.root, ID).is_err(),
        "done status must not grant fresh validation custody after release"
    );
}

#[test]
fn completed_claimed_task_repairs_at_same_revision_then_replays_after_new_epoch() {
    let fixture = fixture();
    claimed_done(&fixture);
    let before = todo::get_task(&fixture.store.root, ID).unwrap().unwrap();
    let prepared = prepare(&fixture);
    complete_historical_done_task(&fixture.store, &prepared).unwrap();
    let after = todo::get_task(&fixture.store.root, ID).unwrap().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.completed_at, before.completed_at);
    assert_eq!(
        target(&fixture).last_verified_status.as_deref(),
        Some("pass")
    );

    fs::write(fixture.repo.join("AGENTS.md"), "later task governance").unwrap();
    fs::write(fixture.repo.join("tracked.txt"), "later source work").unwrap();
    assert_ne!(
        active_validation_epoch(&fixture.repo).unwrap(),
        *fixture.proof.validation_epoch()
    );
    let spawns = validation_spawn_count();
    let cli = VerifyCli::try_parse_from(["verify", "--json"]).unwrap();
    run_verify_cli(&fixture.store, &fixture.repo, cli).unwrap();
    assert_eq!(
        validation_spawn_count(),
        spawns,
        "aggregate replay must not spawn current validation"
    );
    let current = target(&fixture);
    let result = verify_target(&current, &fixture.store.root, &fixture.repo, None).unwrap();
    assert_eq!(result.status, "pass", "{:?}", result.notes);
    assert!(
        crate::plan_governance::collect_unverified_done_todos(&fixture.store.root)
            .unwrap()
            .is_empty(),
        "the actual aggregate proof hook must not block another task on immutable historical evidence"
    );
    let claim = todo::get_work_claim(&fixture.store.root, ID)
        .unwrap()
        .unwrap();
    assert_eq!(
        claim.validation_status,
        crate::core::work_claim::WorkClaimValidationStatus::Passed
    );
    assert_eq!(
        claim.status,
        crate::core::work_claim::WorkClaimStatus::Complete
    );
    connection(&fixture.store, |conn| {
        conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,depends_on,revision)
            VALUES('code_successor','successor','New dependent work','open','3Z','3Z','.','',?1,1)", [ID]).unwrap();
        assert!(
            todo::dependency_completion_gate_on_conn(conn, &fixture.store.root, "code_successor")
                .unwrap()
                .is_none(),
            "new dependent work must accept completed historical proof"
        );
    });
}

#[test]
fn failed_final_journal_append_rolls_back_status_proof_and_capture_events() {
    let fixture = fixture();
    let prepared = prepare(&fixture);
    let before = transactional_events(&fixture);
    connection(&fixture.store, |conn| {
        conn.execute(
            "CREATE TRIGGER reject_history_checkpoint BEFORE INSERT ON events
            WHEN NEW.stream='todo' AND NEW.event_type='task.journal.checkpoint'
            BEGIN SELECT RAISE(ABORT,'injected final checkpoint failure'); END",
            [],
        )
        .unwrap();
    });
    assert!(todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).is_err());
    let task = target(&fixture);
    assert_eq!(task.status, "in_progress");
    assert_eq!(task.revision, 7);
    assert!(task.artifacts.is_none());
    assert_eq!(transactional_events(&fixture), before);
}

#[test]
fn changed_task_cas_rejects_prepared_history_without_any_proof_write() {
    let fixture = fixture();
    let prepared = prepare(&fixture);
    mutate(&fixture, "todo.edit", |conn| {
        conn.execute(
            "UPDATE tasks SET title='New intent',revision=revision+1 WHERE id=?1",
            [ID],
        )?;
        Ok(())
    });
    let before = transactional_events(&fixture);
    let result = todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).unwrap();
    assert_eq!(result["status"], "conflict");
    assert!(target(&fixture).artifacts.is_none());
    assert_eq!(transactional_events(&fixture), before);
}

#[test]
fn completed_task_repair_rechecks_same_revision_baseline_before_writing() {
    let fixture = fixture();
    claimed_done(&fixture);
    let prepared = prepare(&fixture);
    mutate(&fixture, "verify.persist", |conn| {
        conn.execute(
            "UPDATE task_verification SET verification_artifacts='{}' WHERE todo_id=?1",
            [ID],
        )?;
        Ok(())
    });
    let before = transactional_events(&fixture);
    let error = complete_historical_done_task(&fixture.store, &prepared).unwrap_err();
    assert!(error.to_string().contains("STALE_TASK_VERIFICATION"));
    assert_eq!(target(&fixture).artifacts.as_deref(), Some("{}"));
    assert_eq!(
        target(&fixture).last_verified_status.as_deref(),
        Some("CLAIMED")
    );
    assert_eq!(transactional_events(&fixture), before);
}

#[test]
fn historical_completion_never_erases_additional_task_proof_obligations() {
    for raw in [
        "[]",
        "[\"state_commit\"]",
        "[\"validate_passes\",\"state_commit\"]",
        "[\"validated_commit\",\"validate_passes\"]",
        "[\"validate_passes\",\"validate_passes\"]",
        "{}",
    ] {
        assert!(ensure_historical_proof_plan(Some(raw)).is_err(), "{raw}");
    }
    assert!(ensure_historical_proof_plan(None).is_ok());
    assert!(ensure_historical_proof_plan(Some("[\"validate_passes\"]")).is_ok());
    assert!(ensure_historical_proof_plan(Some("[\"validated_commit\"]")).is_ok());
    let fixture = fixture();
    let mut target = target(&fixture);
    target.proof_plan = Some("[\"validate_passes\",\"state_commit\"]".into());
    let before = transactional_events(&fixture);
    let error = prepare_historical_completion_from_evidence(
        &fixture.store,
        &fixture.repo,
        target,
        fixture.proof.clone(),
        fixture.integration.clone(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("TASK_PROOF_UNSUPPORTED"));
    assert_eq!(transactional_events(&fixture), before);
}

#[test]
fn historical_commit_cli_is_read_only_and_rejects_stale_listing_combination() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: temp.path().join("absent"),
    };
    let sha = "a".repeat(40);
    for args in [
        vec!["verify", "commit", &sha],
        vec!["verify", "commit", &sha, "--stale"],
    ] {
        let cli = VerifyCli::try_parse_from(args).unwrap();
        assert!(is_commit_lookup(&cli));
        let spawns = validation_spawn_count();
        assert!(run_verify_cli(&store, temp.path(), cli).is_err());
        assert_eq!(validation_spawn_count(), spawns);
        assert!(
            !store.root.exists(),
            "lookup must not initialize a missing database"
        );
    }
    assert!(todo::TodoCli::try_parse_from(["todo", "done", ID, "--commit", &sha]).is_err());
    assert!(
        todo::TodoCli::try_parse_from([
            "todo",
            "done",
            ID,
            "--validated",
            "--commit",
            &sha,
            "--artifact",
            "x"
        ])
        .is_err()
    );
    assert!(
        todo::TodoCli::try_parse_from(["todo", "done", ID, "--validated", "--commit", &sha])
            .is_ok()
    );
}

#[test]
fn malformed_historical_baseline_cannot_fall_back_to_current_validation() {
    let fixture = fixture();
    let mut target = target(&fixture);
    target.status = "done".into();
    target.proof_plan = Some("[\"validated_commit\"]".into());
    for artifact in [None, Some("{}".to_owned()), Some("not-json".to_owned())] {
        target.artifacts = artifact;
        assert!(!requires_current_validation(&target));
        let spawns = validation_spawn_count();
        assert_ne!(
            verify_target(&target, &fixture.store.root, &fixture.repo, None)
                .unwrap()
                .status,
            "pass"
        );
        assert_eq!(validation_spawn_count(), spawns);
    }
}

#[test]
fn historical_witness_cannot_substitute_another_target_branch() {
    let fixture = fixture();
    let mut witness = fixture.integration.clone();
    witness.base_branch = "unreviewed-branch".into();
    assert!(
        prepare_historical_completion_from_evidence(
            &fixture.store,
            &fixture.repo,
            target(&fixture),
            fixture.proof.clone(),
            witness,
        )
        .is_err()
    );
    assert!(target(&fixture).artifacts.is_none());
}

#[test]
fn prepared_done_handoff_roundtrips_and_rejects_mismatched_commit_or_request() {
    let fixture = fixture();
    let prepared = prepare(&fixture);
    let request_id = "01TESTHANDOFFREQ0000000001";
    let handoff_path = write_prepared_done_handoff(&fixture.store, request_id, &prepared).unwrap();
    assert!(handoff_path.is_file());

    // Wrong commit rejects and consumes the file cleanly.
    let wrong_commit = "f".repeat(40);
    let err = consume_prepared_done_handoff(
        &fixture.store,
        &fixture.repo,
        ID,
        Some(&wrong_commit),
        request_id,
    )
    .unwrap_err();
    assert!(err.to_string().contains("PREPARED_DONE_HANDOFF_MISMATCH"));
    assert!(!handoff_path.exists());

    // Valid request_id + commit re-hydrates from canonical journal and passes.
    write_prepared_done_handoff(&fixture.store, request_id, &prepared).unwrap();
    let consumed = consume_prepared_done_handoff(
        &fixture.store,
        &fixture.repo,
        ID,
        Some(fixture.proof.candidate_sha()),
        request_id,
    )
    .unwrap()
    .unwrap();
    assert_eq!(consumed.expected_revision(), prepared.expected_revision());
    assert!(!handoff_path.exists());
}

#[test]
fn missing_artifacts_remediation_surfaces_historical_commit_and_regen_guidance() {
    let fixture = fixture();
    let msg =
        missing_artifacts_remediation(&fixture.store.root, ID, "Missing verification_artifacts.");
    assert!(msg.contains("decapod todo done"));
    assert!(msg.contains(&format!(
        "--validated --commit {}",
        fixture.proof.candidate_sha()
    )));
    assert!(msg.contains(&format!("decapod qa verify regen {ID}")));
}

#[test]
fn missing_artifacts_remediation_omits_receipt_after_same_generation_reclaim() {
    let fixture = fixture();
    let actor = crate::current_agent_id();
    mutate(&fixture, "todo.session.cleanup", |conn| {
        conn.execute(
            "UPDATE tasks SET assigned_to='', assigned_at=NULL, owner=NULL, revision=revision+1
             WHERE id=?1",
            [ID],
        )?;
        Ok(())
    });
    mutate(&fixture, "todo.claim", |conn| {
        conn.execute(
            "UPDATE tasks SET assigned_to=?1, owner=?1, assigned_at='2Z', revision=revision+1
             WHERE id=?2",
            params![actor, ID],
        )?;
        Ok(())
    });
    claimed_done(&fixture);

    let done = target(&fixture);
    assert_eq!(done.status, "done");
    let original_events = transactional_events(&fixture);
    let guidance =
        missing_artifacts_remediation(&fixture.store.root, ID, "Missing verification_artifacts.");
    assert!(
        !guidance.contains(fixture.proof.candidate_sha()),
        "{guidance}"
    );
    assert!(!guidance.contains("decapod todo done"), "{guidance}");
    assert!(guidance.contains(&format!("decapod qa verify regen {ID}")));
    assert!(guidance.contains(&format!("decapod qa verify recover --artifact {ID}=")));
    let failure = prepare_historical_completion_from_evidence(
        &fixture.store,
        &fixture.repo,
        done,
        fixture.proof.clone(),
        fixture.integration.clone(),
    )
    .unwrap_err();
    assert!(
        failure
            .to_string()
            .contains("VALIDATION_HISTORY_TASK_STALE")
    );
    assert_eq!(target(&fixture).status, "done");
    assert_eq!(transactional_events(&fixture), original_events);
}

#[test]
fn post_completion_release_keeps_historical_repair_scoped_to_verified_task() {
    let fixture = fixture();
    claimed_done(&fixture);
    let other_id = "code_unrelated_claimed";
    connection(&fixture.store, |conn| {
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,completed_at,dir_path,scope,depends_on,revision)
            VALUES(?1,'other','Unrelated done task','done','2Z','2Z','2Z','.','','',1)",
            [other_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_verification(todo_id,proof_plan,last_verified_status,updated_at)
            VALUES(?1,'[\"validate_passes\"]','CLAIMED','2Z')",
            [other_id],
        )
        .unwrap();
    });

    let verified_guidance =
        missing_artifacts_remediation(&fixture.store.root, ID, "Missing verification_artifacts.");
    assert!(
        verified_guidance.contains(&format!(
            "decapod todo done {ID} --validated --commit {}",
            fixture.proof.candidate_sha()
        )),
        "{verified_guidance}"
    );

    let unrelated_guidance = missing_artifacts_remediation(
        &fixture.store.root,
        other_id,
        "Missing verification_artifacts.",
    );
    assert!(
        !unrelated_guidance.contains(fixture.proof.candidate_sha()),
        "{unrelated_guidance}"
    );
    assert!(
        !unrelated_guidance.contains("decapod todo done"),
        "{unrelated_guidance}"
    );
    assert!(unrelated_guidance.contains(&format!("decapod qa verify regen {other_id}")));

    let before_unverified =
        crate::plan_governance::collect_unverified_done_todos(&fixture.store.root).unwrap();
    assert!(before_unverified.iter().any(|id| id == ID));
    assert!(before_unverified.iter().any(|id| id == other_id));

    let before_rev = todo::get_task(&fixture.store.root, ID)
        .unwrap()
        .unwrap()
        .revision;
    let prepared = prepare(&fixture);
    complete_historical_done_task(&fixture.store, &prepared).unwrap();
    assert_eq!(
        todo::get_task(&fixture.store.root, ID)
            .unwrap()
            .unwrap()
            .revision,
        before_rev
    );

    let after_unverified =
        crate::plan_governance::collect_unverified_done_todos(&fixture.store.root).unwrap();
    assert!(
        !after_unverified.iter().any(|id| id == ID),
        "repaired task should be cleared from unverified list: {after_unverified:?}"
    );
    assert!(
        after_unverified.iter().any(|id| id == other_id),
        "unrelated task must remain unaffected by repairing {ID}: {after_unverified:?}"
    );
}

#[test]
fn same_owner_reclaim_after_lease_expiry_completes_merged_task_2390() {
    let _actor_guard = todo::authoring::test_current_agent_id_guard("same-owner-2390");
    // Capture validation at 2Z while lease 10Z is active; at real wall-clock time
    // the lease has expired while the candidate is already integrated on master.
    let fixture = fixture_with_scope("", "10Z");
    let actor = crate::current_agent_id();

    // Offline integrated candidate hint recognizes the merged validated commit.
    assert_eq!(
        validation_history::latest_integrated_candidate_for_task(
            &fixture.repo,
            &fixture.store,
            ID,
        )
        .as_deref(),
        Some(fixture.proof.candidate_sha())
    );

    // Same owner re-claims after expiry without specifying --intent-anchor;
    // existing intent_anchor and lease_generation stay intact while revision bumps.
    let (before_rev, before_gen, before_intent): (i64, i64, String) =
        connection(&fixture.store, |conn| {
            conn.query_row(
                "SELECT revision, COALESCE(lease_generation, 0), COALESCE(intent_anchor, '')
                 FROM tasks WHERE id = ?1",
                [ID],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
        });
    let claim = todo::claim_task_with_lease_local(
        &fixture.store.root,
        ID,
        &actor,
        todo::ClaimMode::Exclusive,
        Some(3600),
        None,
    )
    .unwrap();
    assert_eq!(claim["status"], "ok", "{claim}");
    let (after_rev, after_gen, after_intent): (i64, i64, String) =
        connection(&fixture.store, |conn| {
            conn.query_row(
                "SELECT revision, COALESCE(lease_generation, 0), COALESCE(intent_anchor, '')
                 FROM tasks WHERE id = ?1",
                [ID],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
        });
    assert_eq!(after_rev, before_rev + 1);
    assert_eq!(after_gen, before_gen);
    assert_eq!(after_intent, before_intent);

    // Historical completion succeeds for the merged validated candidate.
    let prepared = prepare(&fixture);
    let result = todo::complete_prepared_task_for_test(&fixture.store, ID, &prepared).unwrap();
    assert_eq!(result["status"], "ok", "{result}");
    let done = todo::get_task(&fixture.store.root, ID).unwrap().unwrap();
    assert_eq!(done.status, "done");
}

#[test]
fn historical_completion_actor_policy_allows_done_unowned_reconcile_and_blocks_active_non_owner() {
    let make_target = |status: &str, assigned_to: Option<&str>| VerifyTarget {
        todo_id: "feat_01ma60aeh20z69es".to_string(),
        revision: 3,
        status: status.to_string(),
        assigned_to: assigned_to.map(ToString::to_string),
        proof_plan: None,
        artifacts: None,
        last_verified_at: None,
        last_verified_status: None,
        verification_policy_days: 90,
    };

    // Original owner is always permitted regardless of status.
    assert!(historical_completion_actor_allowed(
        Some(&make_target("in_progress", Some("agent-a"))),
        "agent-a",
        "agent-a",
    ));

    // Active (open / in_progress) tasks NEVER permit non-owner historical completion.
    assert!(!historical_completion_actor_allowed(
        Some(&make_target("open", None)),
        "agent-a",
        "agent-b",
    ));
    assert!(!historical_completion_actor_allowed(
        Some(&make_target("in_progress", Some("agent-a"))),
        "agent-a",
        "agent-b",
    ));

    // Done tasks that still carry an active owner STILL reject non-owners.
    assert!(!historical_completion_actor_allowed(
        Some(&make_target("done", Some("agent-a"))),
        "agent-a",
        "agent-b",
    ));

    // Already-done, unowned sibling tasks permit non-spoofing cross-agent reconciliation (#2574).
    assert!(historical_completion_actor_allowed(
        Some(&make_target("done", None)),
        "agent-a",
        "agent-b",
    ));
    assert!(historical_completion_actor_allowed(
        Some(&make_target("done", Some("   "))),
        "agent-a",
        "agent-b",
    ));

    // Missing inspected target fails closed for non-owners.
    assert!(!historical_completion_actor_allowed(
        None, "agent-a", "agent-b",
    ));
}
