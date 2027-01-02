// Moved from src/decapod/plan_governance.rs
use super::*;

#[test]
fn accepted_global_conflict_has_one_source_backed_blocker_across_all_phases() {
    use crate::core::{
        custody, governance_document,
        intent_reconcile::selected::{Relation, RootRequirement, SelectedWork},
        repository_profile::RepositoryContract,
        trajectory::{self, TrajectoryInit},
        validation_rules::{EvaluationPhase, RuleVerdict},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let plan = init_plan(
        root,
        InitPlanInput {
            title: "Global model".into(),
            intent: "Apply every accepted relation".into(),
            todo_ids: vec!["task:global".into()],
            proof_hooks: vec![],
            unknowns: vec![],
            human_questions: vec![],
            stop_conditions: vec![],
            unresolved_contradictions: vec![],
            deferred_questions: vec![],
            constraints: Default::default(),
            phases: vec![],
        },
    )
    .unwrap();
    trajectory::init_trajectory(
        root,
        TrajectoryInit {
            run_id: "global".into(),
            task_id: Some("task:global".into()),
            intent_id: Some("intent:global".into()),
            original_intent: "Use the complete accepted relation set".into(),
            derived_intent: "Evaluate joint consistency".into(),
            active_boundaries: vec![],
            repo_scope: vec![],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    let document = governance_document::load(root).unwrap().unwrap();
    let record: custody::IntentRecord =
        serde_json::from_value(document.intents["intent:global"].clone()).unwrap();
    let mut work = SelectedWork {
        schema_version: "1.0.0".into(),
        id: "global".into(),
        intent_id: record.id.clone(),
        instruction_revision: record.instruction_revision().unwrap(),
        roots: ["R1", "R2", "R3"]
            .into_iter()
            .map(|id| RootRequirement {
                id: id.into(),
                checks: vec!["check".into()],
            })
            .collect(),
        relations: [
            ("R1", "A", "B", "eq"),
            ("R2", "B", "C", "eq"),
            ("R3", "A", "C", "ne"),
        ]
        .into_iter()
        .map(|(id, left, right, kind)| Relation {
            id: id.into(),
            requirement: id.into(),
            left: left.into(),
            right: right.into(),
            kind: kind.into(),
        })
        .collect(),
    };
    let mut config = crate::cli::DecapodProjectConfig::default();
    config.repo.base_branch = Some("main".into());
    config.proof.repository_contract = Some(RepositoryContract {
        canonical_local_target: true,
        reviewed_commands_digest: String::new(),
        source_coverage: vec![],
        executions: Default::default(),
        targets: Default::default(),
        non_verification_paths: Vec::new(),
    });
    config.proof.selected_work = Some(work.clone());
    fs::write(
        root.join(".decapod/config.toml"),
        toml::to_string(&config).unwrap(),
    )
    .unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Model Fixture")
            .env("GIT_AUTHOR_EMAIL", "model@example.invalid")
            .env("GIT_COMMITTER_NAME", "Model Fixture")
            .env("GIT_COMMITTER_EMAIL", "model@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-b", "main"]);
    git(&["add", ".decapod/config.toml", ".decapod/governance.json"]);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "scripted accepted model",
    ]);
    let base = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "-b", "work"]);
    let initial = instruction_readiness_at(root, &plan, EvaluationPhase::PreExecution).unwrap();
    assert_eq!(
        initial.global_consistency.as_ref().unwrap().verdict,
        RuleVerdict::Fail
    );
    assert_eq!(
        initial
            .global_consistency
            .as_ref()
            .unwrap()
            .conflicting_relations,
        ["R1", "R2", "R3"]
    );
    for phase in [
        EvaluationPhase::PreExecution,
        EvaluationPhase::DuringExecution,
        EvaluationPhase::Validation,
        EvaluationPhase::Publication,
    ] {
        let report = instruction_readiness_at(root, &plan, phase.clone()).unwrap();
        assert_eq!(report.source_revision, initial.source_revision);
        assert_eq!(report.blockers, initial.blockers);
        assert_eq!(report.remediation, initial.remediation);
        assert!(ensure_instruction_ready_at(root, &plan, phase, "NEEDS_HUMAN_INPUT").is_err());
    }
    assert!(
        patch_plan(
            root,
            PlanPatch {
                state: Some(PlanState::Approved),
                ..Default::default()
            }
        )
        .is_err()
    );
    let mut legacy = plan.clone();
    legacy.state = PlanState::Approved;
    legacy.phases.push(Phase {
        id: "work".into(),
        name: "Work".into(),
        description: "Legacy approved phase".into(),
        entry_gates: vec![],
        exit_gates: vec![],
        entered: true,
        completed: true,
        entered_at: Some("1780000000Z".into()),
        completed_at: Some("1780000001Z".into()),
    });
    save_plan(root, &legacy).unwrap();
    let missing_store = root.join(".decapod/data");
    assert!(
        ensure_execute_ready(ExecuteCheckInput {
            project_root: root,
            store_root: &missing_store,
            todo_id: Some("task:global")
        })
        .unwrap_err()
        .to_string()
        .contains("NEEDS_HUMAN_INPUT"),
        "missing TODO projection must not hide the actual conflict"
    );
    work.relations[2].kind = "eq".into();
    config.proof.selected_work = Some(work);
    fs::write(
        root.join(".decapod/config.toml"),
        toml::to_string(&config).unwrap(),
    )
    .unwrap();
    assert_eq!(
        instruction_readiness_at(root, &legacy, EvaluationPhase::PreExecution)
            .unwrap()
            .verdict,
        RuleVerdict::Fail,
        "proposal is not acceptance"
    );
    git(&["add", ".decapod/config.toml"]);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "separately accept satisfiable model",
    ]);
    let repaired = git(&["rev-parse", "HEAD"]);
    git(&["merge-base", "--is-ancestor", &base, &repaired]);
    git(&["update-ref", "refs/heads/main", &repaired, &base]);
    let current = instruction_readiness_at(root, &legacy, EvaluationPhase::PreExecution).unwrap();
    assert_eq!(
        current.global_consistency.as_ref().unwrap().verdict,
        RuleVerdict::Pass
    );
    assert_ne!(current.source_revision, initial.source_revision);
    assert_eq!(current.verdict, RuleVerdict::Fail);
    assert_eq!(
        current.remediation.as_ref().unwrap().error_code,
        "NEEDS_PLAN_APPROVAL"
    );
    assert!(
        !current
            .remediation
            .as_ref()
            .unwrap()
            .human_authorization_required
    );
    assert!(
        ensure_execute_ready(ExecuteCheckInput {
            project_root: root,
            store_root: &missing_store,
            todo_id: Some("task:global"),
        })
        .unwrap_err()
        .to_string()
        .contains("NEEDS_PLAN_APPROVAL"),
        "a repaired policy must not revive a legacy approval"
    );
    let approved = patch_plan(
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let after_approval =
        instruction_readiness_at(root, &approved, EvaluationPhase::PreExecution).unwrap();
    assert_eq!(after_approval.verdict, RuleVerdict::Pass);
    assert_eq!(after_approval.source_revision, current.source_revision);
    assert!(!approved.phases[0].entered);
    assert!(!approved.phases[0].completed);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "unrelated accepted target movement",
    ]);
    let advanced = git(&["rev-parse", "HEAD"]);
    git(&["update-ref", "refs/heads/main", &advanced, &repaired]);
    assert_eq!(
        instruction_readiness_at(root, &approved, EvaluationPhase::PreExecution)
            .unwrap()
            .verdict,
        RuleVerdict::Pass,
        "unchanged accepted selected-work policy must preserve approval"
    );

    config.proof.selected_work.as_mut().unwrap().relations[2].right = "D".into();
    fs::write(
        root.join(".decapod/config.toml"),
        toml::to_string(&config).unwrap(),
    )
    .unwrap();
    git(&["add", ".decapod/config.toml"]);
    git(&[
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-m",
        "accept a different satisfiable relation set",
    ]);
    let revised = git(&["rev-parse", "HEAD"]);
    git(&["update-ref", "refs/heads/main", &revised, &advanced]);
    let stale = instruction_readiness_at(root, &approved, EvaluationPhase::PreExecution).unwrap();
    assert_eq!(stale.global_consistency.unwrap().verdict, RuleVerdict::Pass);
    assert_eq!(stale.remediation.unwrap().error_code, "NEEDS_PLAN_APPROVAL");
    assert_eq!(
        initial.verdict,
        RuleVerdict::Fail,
        "repair cannot erase the retained negative observation"
    );
}

#[test]
fn human_input_gate_blocks_empty_intent() {
    let dir = tempfile::tempdir().unwrap();
    let plan = init_plan(
        dir.path(),
        InitPlanInput {
            title: "Title".to_string(),
            intent: "".to_string(),
            todo_ids: vec!["T1".to_string()],
            proof_hooks: vec!["validate_passes".to_string()],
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
    assert_eq!(plan.state, PlanState::Draft);
}

fn phase(id: &str) -> Phase {
    Phase {
        id: id.to_string(),
        name: id.to_string(),
        description: format!("{id} work"),
        entry_gates: vec![],
        exit_gates: vec![],
        entered: false,
        completed: false,
        entered_at: None,
        completed_at: None,
    }
}

#[test]
fn phases_are_entered_in_order_and_done_requires_all_phases() {
    let dir = tempfile::tempdir().unwrap();
    init_plan(
        dir.path(),
        InitPlanInput {
            title: "ordered".to_string(),
            intent: "prove ordered execution".to_string(),
            todo_ids: vec![],
            proof_hooks: vec!["validate_passes".to_string()],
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
    add_phase(dir.path(), phase("plan")).unwrap();
    add_phase(dir.path(), phase("build")).unwrap();
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();

    let blocked = enter_phase(dir.path(), "build").unwrap_err().to_string();
    assert!(blocked.contains("INVALID_PHASE_TRANSITION"));
    enter_phase(dir.path(), "plan").unwrap();
    complete_phase(dir.path(), "plan").unwrap();
    enter_phase(dir.path(), "build").unwrap();
    let incomplete = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Done),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(incomplete.contains("PHASES_INCOMPLETE"));
    complete_phase(dir.path(), "build").unwrap();
    assert_eq!(
        load_plan(dir.path()).unwrap().unwrap().state,
        PlanState::Done
    );
}

fn execution_fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    init_plan(
        dir.path(),
        InitPlanInput {
            title: "Request context survives isolation".to_string(),
            intent: "Deliver the already understood request".to_string(),
            todo_ids: vec!["root-task".to_string()],
            proof_hooks: vec!["focused tests".to_string()],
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
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let store = dir.path().join("isolated-store");
    fs::create_dir_all(&store).unwrap();
    let conn =
        crate::core::db::db_connect(&crate::core::todo::todo_db_path(&store).to_string_lossy())
            .unwrap();
    // Minimal disposable projection fixture: execution checks only task identity.
    conn.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY)", [])
        .unwrap();
    (dir, store)
}

fn execute_check(
    root: &Path,
    store: &Path,
    todo_id: Option<&str>,
) -> Result<GovernedPlan, error::DecapodError> {
    ensure_execute_ready(ExecuteCheckInput {
        project_root: root,
        store_root: store,
        todo_id,
    })
}

fn insert_projection_task(store: &Path, id: &str) {
    let conn =
        crate::core::db::db_connect(&crate::core::todo::todo_db_path(store).to_string_lossy())
            .unwrap();
    conn.execute(
        "INSERT INTO tasks(id) VALUES (?1)",
        crate::core::db::params![id],
    )
    .unwrap();
}

#[test]
fn missing_projection_is_coordination_failure_not_lost_intent() {
    let (dir, store) = execution_fixture();
    let before = fs::read(plan_path(dir.path())).unwrap();
    let message = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("TODO_PROJECTION_MISSING"));
    assert!(!message.contains("NEEDS_HUMAN_INPUT"));
    let payload: serde_json::Value =
        serde_json::from_str(message.split_once("payload=").unwrap().1).unwrap();
    assert_eq!(payload["kind"], "coordination_projection_missing");
    assert_eq!(payload["todo_ids"], json!(["root-task"]));
    assert_eq!(payload["store_root"], json!(store));
    assert_eq!(payload["project_root"], json!(dir.path()));
    assert_eq!(payload["intent_check"], "passed");
    assert_eq!(payload["execution_ready"], false);
    assert_eq!(payload["ownership"], "not_established_by_absence");
    assert!(payload.get("questions").is_none());
    assert!(!payload["recovery"].as_array().unwrap().is_empty());
    assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());
}

#[test]
fn explicit_missing_todo_does_not_fall_back_to_another_plan_task() {
    let (dir, store) = execution_fixture();
    insert_projection_task(&store, "root-task");
    let message = execute_check(dir.path(), &store, Some("other-task"))
        .unwrap_err()
        .to_string();
    assert!(message.contains("TODO_PROJECTION_MISSING"));
    let payload: serde_json::Value =
        serde_json::from_str(message.split_once("payload=").unwrap().1).unwrap();
    assert_eq!(payload["todo_ids"], json!(["other-task"]));
    assert!(execute_check(dir.path(), &store, Some("root-task")).is_ok());
}

#[test]
fn actual_intent_ambiguity_still_requires_human_input_before_projection_lookup() {
    let (dir, store) = execution_fixture();
    for patch in [
        PlanPatch {
            intent: Some(String::new()),
            ..Default::default()
        },
        PlanPatch {
            intent: Some("Clear request".to_string()),
            unknowns: Some(vec!["Scope unknown".to_string()]),
            ..Default::default()
        },
        PlanPatch {
            unknowns: Some(vec![]),
            human_questions: Some(vec!["Which proof is required?".to_string()]),
            ..Default::default()
        },
        PlanPatch {
            human_questions: Some(vec![]),
            unresolved_contradictions: Some(vec!["Preserve and remove API v1".into()]),
            ..Default::default()
        },
    ] {
        patch_plan(dir.path(), patch).unwrap();
        let rejected = patch_plan(
            dir.path(),
            PlanPatch {
                state: Some(PlanState::Approved),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(rejected.contains("NEEDS_HUMAN_INPUT"), "{rejected}");
        let message = execute_check(dir.path(), &store, None)
            .unwrap_err()
            .to_string();
        assert!(message.contains("NEEDS_HUMAN_INPUT"), "{message}");
        assert!(!message.contains("TODO_PROJECTION_MISSING"));
    }
}

#[test]
fn contradictory_prompts_block_approved_plan_before_task_projection_lookup() {
    let (dir, store) = execution_fixture();
    let conflict = "Prompt six requires removing the API that prompt two preserves";
    patch_plan(
        dir.path(),
        PlanPatch {
            unresolved_contradictions: Some(vec![conflict.to_string()]),
            ..Default::default()
        },
    )
    .unwrap();
    let denied = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(denied.contains("NEEDS_HUMAN_INPUT"), "{denied}");
    let before = fs::read(plan_path(dir.path())).unwrap();

    let message = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("NEEDS_HUMAN_INPUT"), "{message}");
    assert!(message.contains("Resolve conflicting requests before execution"));
    assert!(!message.contains("TODO_PROJECTION_MISSING"));
    let payload: serde_json::Value =
        serde_json::from_str(message.split_once("payload=").unwrap().1).unwrap();
    assert_eq!(
        payload["questions"],
        json!([format!(
            "Resolve conflicting requests before execution: {conflict}"
        )])
    );
    assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());

    // A correction reopens plan acceptance; previous approval cannot carry
    // forward to the revised intent contract.
    let revised = patch_plan(
        dir.path(),
        PlanPatch {
            unresolved_contradictions: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(revised.state, PlanState::Draft);
    let not_approved = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(not_approved.contains("NEEDS_PLAN_APPROVAL"));
    approve_plan(dir.path());
    let absent_projection = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(absent_projection.contains("TODO_PROJECTION_MISSING"));
}

#[test]
fn pending_spec_decision_blocks_execution_before_missing_task_lookup() {
    let (dir, store) = execution_fixture();
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    plan.spec_reviews.push(SpecReview {
        path: ".decapod/managed/specs/INTERFACES.md".into(),
        spec_material_hash: "material".into(),
        reviewed_code_fingerprint: "current".into(),
        disposition: SpecReviewDisposition::RequiresDecision,
        reason: "Human choice needed for compatibility".into(),
        decision_ref: None,
        reviewed_diff_fingerprint: None,
    });
    save_plan(dir.path(), &plan).unwrap();
    let blocked = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(blocked.contains("NEEDS_HUMAN_INPUT"), "{blocked}");
    assert!(blocked.contains("pending human spec review"), "{blocked}");
    assert!(!blocked.contains("TODO_PROJECTION_MISSING"), "{blocked}");
}

#[test]
fn instruction_blockers_keep_source_revision_and_remedy_across_phases() {
    use crate::core::validation_rules::{EvaluationPhase, RuleVerdict};
    let (dir, _store) = execution_fixture();
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    plan.unresolved_contradictions
        .push("Keep v1; remove v1".into());
    let expected = instruction_readiness(&plan);
    assert_eq!(expected.verdict, RuleVerdict::Fail);
    assert_eq!(expected.blockers.len(), 1);
    assert_eq!(
        expected.blockers[0].source,
        format!("{PLAN_PATH}#/sections/plan/unresolved_contradictions/0")
    );
    for phase in [
        EvaluationPhase::DuringExecution,
        EvaluationPhase::Validation,
        EvaluationPhase::Publication,
    ] {
        let error = ensure_instruction_ready(&plan, phase.clone(), "NEEDS_HUMAN_INPUT")
            .unwrap_err()
            .to_string();
        let payload: serde_json::Value =
            serde_json::from_str(error.split_once("payload=").unwrap().1).unwrap();
        let payload: InstructionReadiness =
            serde_json::from_value(payload["instruction_readiness"].clone()).unwrap();
        assert_eq!(payload.phase, phase);
        assert_eq!(payload.blockers, expected.blockers);
        assert_eq!(payload.source_revision, expected.source_revision);
        assert_eq!(payload.remediation, expected.remediation);
    }
    plan.state = PlanState::Draft;
    plan.updated_at = "later".into();
    let draft = instruction_readiness(&plan);
    assert_eq!(draft.source_revision, expected.source_revision);
    plan.unresolved_contradictions.clear();
    let repaired = instruction_readiness(&plan);
    assert_eq!(repaired.verdict, RuleVerdict::Pass);
    assert_ne!(repaired.source_revision, expected.source_revision);
    assert!(
        expected.blockers.len() == 1,
        "the prior observation remains a failure"
    );
}

#[test]
fn legacy_approved_conflict_cannot_enter_a_phase() {
    let (dir, _store) = execution_fixture();
    add_phase(dir.path(), phase("build")).unwrap();
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    plan.state = PlanState::Approved;
    plan.unresolved_contradictions
        .push("Keep v1; remove v1".into());
    save_plan(dir.path(), &plan).unwrap();
    let before = fs::read(plan_path(dir.path())).unwrap();
    let rejected = enter_phase(dir.path(), "build").unwrap_err().to_string();
    assert!(rejected.contains("NEEDS_HUMAN_INPUT"), "{rejected}");
    assert!(rejected.contains("during_execution"), "{rejected}");
    assert_eq!(fs::read(plan_path(dir.path())).unwrap(), before);
    let mut repaired = patch_plan(
        dir.path(),
        PlanPatch {
            unresolved_contradictions: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(repaired.state, PlanState::Draft);
    repaired = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(repaired.unresolved_contradictions.is_empty());
    enter_phase(dir.path(), "build").unwrap();
}

#[test]
fn missing_projection_does_not_waive_plan_approval_or_phase_gates() {
    let (dir, store) = execution_fixture();
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Draft),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        execute_check(dir.path(), &store, None)
            .unwrap_err()
            .to_string()
            .contains("NEEDS_PLAN_APPROVAL")
    );
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    add_phase(dir.path(), phase("build")).unwrap();
    approve_plan(dir.path());
    assert!(
        execute_check(dir.path(), &store, None)
            .unwrap_err()
            .to_string()
            .contains("TODO_PROJECTION_MISSING")
    );
    insert_projection_task(&store, "root-task");
    assert!(
        execute_check(dir.path(), &store, None)
            .unwrap_err()
            .to_string()
            .contains("PHASE_REQUIRED")
    );
    enter_phase(dir.path(), "build").unwrap();
    assert!(execute_check(dir.path(), &store, None).is_ok());
}

#[test]
fn projection_query_failure_is_not_reported_as_absence() {
    let (dir, store) = execution_fixture();
    let conn =
        crate::core::db::db_connect(&crate::core::todo::todo_db_path(&store).to_string_lossy())
            .unwrap();
    conn.execute("DROP TABLE tasks", []).unwrap();
    let error = execute_check(dir.path(), &store, None).unwrap_err();
    assert!(matches!(error, error::DecapodError::StorageError(_)));
    assert!(!error.to_string().contains("TODO_PROJECTION_MISSING"));
}

fn scope_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    scope_git(dir.path(), &["init", "-q", "-b", "master"]);
    scope_git(dir.path(), &["config", "user.name", "Scope Test"]);
    scope_git(
        dir.path(),
        &["config", "user.email", "scope@example.invalid"],
    );
    fs::create_dir(dir.path().join("protected")).unwrap();
    fs::write(dir.path().join("protected/original file.txt"), "base\n").unwrap();
    scope_git(dir.path(), &["add", "."]);
    scope_git(dir.path(), &["commit", "-qm", "accepted base"]);
    scope_git(dir.path(), &["checkout", "-qb", "candidate"]);
    dir
}
fn scope_git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn scope_rejects_clean_committed_rename_and_deleted_forbidden_source() {
    let dir = scope_repo();
    scope_git(
        dir.path(),
        &["mv", "protected/original file.txt", "allowed.txt"],
    );
    scope_git(dir.path(), &["commit", "-qm", "rename forbidden source"]);
    let constraints = ScopeConstraints {
        forbidden_paths: vec!["protected".into()],
        file_touch_budget: None,
    };
    let error = enforce_scope_constraints(dir.path(), &constraints)
        .unwrap_err()
        .to_string();
    assert!(error.contains("SCOPE_VIOLATION"));
    assert!(error.contains("protected/original file.txt"));
    let budget = ScopeConstraints {
        forbidden_paths: vec![],
        file_touch_budget: Some(1),
    };
    assert!(
        enforce_scope_constraints(dir.path(), &budget)
            .unwrap_err()
            .to_string()
            .contains("file-touch budget")
    );
}
#[test]
fn scope_counts_union_of_committed_staged_unstaged_and_untracked_paths() {
    let dir = scope_repo();
    fs::write(dir.path().join("committed.txt"), "committed").unwrap();
    scope_git(dir.path(), &["add", "."]);
    scope_git(dir.path(), &["commit", "-qm", "committed path"]);
    fs::write(dir.path().join("staged.txt"), "staged").unwrap();
    scope_git(dir.path(), &["add", "staged.txt"]);
    fs::write(dir.path().join("protected/original file.txt"), "unstaged").unwrap();
    fs::write(dir.path().join("untracked.txt"), "untracked").unwrap();
    let mut budget = ScopeConstraints {
        forbidden_paths: vec![],
        file_touch_budget: Some(3),
    };
    assert!(enforce_scope_constraints(dir.path(), &budget).is_err());
    budget.file_touch_budget = Some(4);
    enforce_scope_constraints(dir.path(), &budget).unwrap();
}
#[test]
fn scope_preserves_quoted_paths_and_directory_boundaries_and_fails_without_base() {
    let dir = scope_repo();
    fs::write(dir.path().join("protected/quoted\"name\n.txt"), "new").unwrap();
    let constraints = ScopeConstraints {
        forbidden_paths: vec!["protected".into()],
        file_touch_budget: None,
    };
    assert!(enforce_scope_constraints(dir.path(), &constraints).is_err());
    let paths = std::collections::BTreeSet::from(["protected-other/file".into()]);
    enforce_scope_paths(&constraints, &paths).unwrap();
    scope_git(dir.path(), &["branch", "-D", "master"]);
    assert!(
        enforce_scope_constraints(dir.path(), &constraints)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_EVIDENCE_UNAVAILABLE")
    );
}

#[test]
fn staged_revert_cannot_hide_a_forbidden_committed_head_from_execution_scope() {
    let dir = scope_repo();
    fs::write(
        dir.path().join("protected/original file.txt"),
        "forbidden commit",
    )
    .unwrap();
    scope_git(dir.path(), &["commit", "-am", "forbidden edit"]);
    scope_git(
        dir.path(),
        &["checkout", "master", "--", "protected/original file.txt"],
    );
    let constraints = ScopeConstraints {
        forbidden_paths: vec!["protected".into()],
        file_touch_budget: None,
    };
    assert!(
        enforce_scope_constraints(dir.path(), &constraints)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_VIOLATION")
    );
}

#[test]
fn scope_checks_staged_accepted_merge_without_counting_inherited_edits() {
    let dir = scope_repo();
    let root = dir.path();
    let protected_path = "protected/original file.txt";
    fs::write(root.join("allowed.txt"), "candidate").unwrap();
    scope_git(root, &["add", "allowed.txt"]);
    scope_git(root, &["commit", "-qm", "candidate change"]);
    scope_git(root, &["checkout", "-q", "master"]);
    fs::write(root.join(protected_path), "accepted upstream").unwrap();
    scope_git(root, &["commit", "-qam", "advance accepted target"]);
    scope_git(root, &["checkout", "-q", "candidate"]);
    scope_git(root, &["merge", "--no-ff", "--no-commit", "master"]);

    let constraints = ScopeConstraints {
        forbidden_paths: vec!["protected".into()],
        file_touch_budget: Some(1),
    };
    enforce_scope_constraints(root, &constraints).unwrap();

    fs::write(root.join(protected_path), "forbidden candidate change").unwrap();
    let denied = ScopeConstraints {
        file_touch_budget: None,
        ..constraints
    };
    assert!(
        enforce_scope_constraints(root, &denied)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_VIOLATION")
    );
    scope_git(root, &["add", protected_path]);
    fs::write(root.join(protected_path), "accepted upstream").unwrap();
    assert!(
        enforce_scope_constraints(root, &denied)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_VIOLATION")
    );
}

#[test]
fn scope_refuses_unaccepted_or_unresolved_merge_sources() {
    let dir = scope_repo();
    let root = dir.path();
    let protected_path = "protected/original file.txt";
    scope_git(root, &["checkout", "-qb", "other", "master"]);
    fs::write(root.join(protected_path), "unaccepted").unwrap();
    scope_git(root, &["commit", "-qam", "unaccepted change"]);
    scope_git(root, &["checkout", "-q", "candidate"]);
    scope_git(root, &["merge", "--no-ff", "--no-commit", "other"]);
    assert!(
        collect_candidate_changed_files(root)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_EVIDENCE_UNAVAILABLE")
    );
    scope_git(root, &["merge", "--abort"]);

    fs::write(root.join(protected_path), "candidate conflict").unwrap();
    scope_git(root, &["commit", "-qam", "candidate change"]);
    scope_git(root, &["checkout", "-q", "master"]);
    fs::write(root.join(protected_path), "accepted conflict").unwrap();
    scope_git(root, &["commit", "-qam", "accepted change"]);
    scope_git(root, &["checkout", "-q", "candidate"]);
    let merge = Command::new("git")
        .current_dir(root)
        .args(["merge", "--no-ff", "--no-commit", "master"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    assert!(
        collect_candidate_changed_files(root)
            .unwrap_err()
            .to_string()
            .contains("SCOPE_EVIDENCE_UNAVAILABLE")
    );
    fs::write(root.join(protected_path), "accepted conflict").unwrap();
    scope_git(root, &["add", protected_path]);
    assert!(
        collect_candidate_changed_files(root)
            .unwrap()
            .contains(protected_path)
    );
}

fn approve_plan(root: &Path) {
    patch_plan(
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
}

fn approval_gate() -> Gate {
    Gate {
        description: "Current contract reviewed".into(),
        required_artifacts: vec![],
        validation_checks: vec![],
        satisfied: false,
        satisfied_at: None,
    }
}

fn progressed_plan(state: PlanState) -> (tempfile::TempDir, PathBuf) {
    let (dir, store) = execution_fixture();
    insert_projection_task(&store, "root-task");
    let mut first = phase("first");
    first.entry_gates.push(approval_gate());
    first.exit_gates.push(approval_gate());
    add_phase(dir.path(), first).unwrap();
    add_phase(dir.path(), phase("second")).unwrap();
    approve_plan(dir.path());
    satisfy_gate(dir.path(), "first", "entry", 0).unwrap();
    satisfy_gate(dir.path(), "first", "exit", 0).unwrap();
    enter_phase(dir.path(), "first").unwrap();
    complete_phase(dir.path(), "first").unwrap();
    if state == PlanState::Done {
        enter_phase(dir.path(), "second").unwrap();
        complete_phase(dir.path(), "second").unwrap();
    } else if state == PlanState::Approved {
        approve_plan(dir.path());
    }
    assert_eq!(load_plan(dir.path()).unwrap().unwrap().state, state);
    (dir, store)
}

fn assert_acceptance_invalidated(plan: &GovernedPlan) {
    assert_eq!(plan.state, PlanState::Draft);
    for phase in &plan.phases {
        assert!(!phase.entered && !phase.completed);
        assert!(phase.entered_at.is_none() && phase.completed_at.is_none());
        for gate in phase.entry_gates.iter().chain(&phase.exit_gates) {
            assert!(!gate.satisfied);
            assert!(gate.satisfied_at.is_none());
        }
    }
}

#[test]
fn contract_edits_revoke_every_accepted_state_and_all_phase_evidence() {
    let patches = vec![
        PlanPatch {
            title: Some("Revised title".into()),
            ..Default::default()
        },
        PlanPatch {
            intent: Some("Different accepted work".into()),
            ..Default::default()
        },
        PlanPatch {
            todo_ids: Some(vec!["replacement".into()]),
            ..Default::default()
        },
        PlanPatch {
            proof_hooks: Some(vec!["different proof".into()]),
            ..Default::default()
        },
        PlanPatch {
            unknowns: Some(vec!["new unknown".into()]),
            ..Default::default()
        },
        PlanPatch {
            human_questions: Some(vec!["new question".into()]),
            ..Default::default()
        },
        PlanPatch {
            stop_conditions: Some(vec!["new stop".into()]),
            ..Default::default()
        },
        PlanPatch {
            unresolved_contradictions: Some(vec!["new conflict".into()]),
            ..Default::default()
        },
        PlanPatch {
            deferred_questions: Some(vec!["new deferral".into()]),
            ..Default::default()
        },
        PlanPatch {
            constraints: Some(ScopeConstraints {
                forbidden_paths: vec!["private/**".into()],
                file_touch_budget: Some(1),
            }),
            ..Default::default()
        },
        PlanPatch {
            phases: Some(vec![phase("replacement")]),
            ..Default::default()
        },
    ];
    for state in [PlanState::Approved, PlanState::Executing, PlanState::Done] {
        for patch in &patches {
            let (dir, store) = progressed_plan(state.clone());
            let changed = patch_plan(dir.path(), patch.clone()).unwrap();
            assert_acceptance_invalidated(&changed);
            let blocked = execute_check(dir.path(), &store, None)
                .unwrap_err()
                .to_string();
            let expected = if has_unresolved_intent_requirements(&changed) {
                "NEEDS_HUMAN_INPUT"
            } else {
                "NEEDS_PLAN_APPROVAL"
            };
            assert!(blocked.contains(expected), "{blocked}");
            assert!(
                enter_phase(dir.path(), &changed.phases[0].id)
                    .unwrap_err()
                    .to_string()
                    .contains(expected)
            );
            assert!(
                complete_phase(dir.path(), &changed.phases[0].id)
                    .unwrap_err()
                    .to_string()
                    .contains(expected)
            );
        }
    }
}

#[test]
fn identical_contract_updates_preserve_acceptance_progress_and_reviews() {
    for state in [PlanState::Approved, PlanState::Executing, PlanState::Done] {
        let (dir, _) = progressed_plan(state);
        let before = load_plan(dir.path()).unwrap().unwrap();
        let changed = patch_plan(
            dir.path(),
            PlanPatch {
                title: Some(before.title.clone()),
                intent: Some(before.intent.clone()),
                todo_ids: Some(before.todo_ids.clone()),
                proof_hooks: Some(before.proof_hooks.clone()),
                unknowns: Some(before.unknowns.clone()),
                human_questions: Some(before.human_questions.clone()),
                stop_conditions: Some(before.stop_conditions.clone()),
                unresolved_contradictions: Some(before.unresolved_contradictions.clone()),
                deferred_questions: Some(before.deferred_questions.clone()),
                constraints: Some(before.constraints.clone()),
                phases: Some(before.phases.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(changed.state, before.state);
        assert_eq!(changed.phases, before.phases);
        assert_eq!(changed.spec_reviews, before.spec_reviews);
        let updated = update_phase(
            dir.path(),
            "first",
            Some("first".into()),
            Some("first work".into()),
        )
        .unwrap();
        assert_eq!(updated.state, before.state);
        assert_eq!(updated.phases, before.phases);
        let updated = update_gate(
            dir.path(),
            "first",
            true,
            0,
            "Current contract reviewed".into(),
        )
        .unwrap();
        assert_eq!(updated.state, before.state);
        assert_eq!(updated.phases, before.phases);
    }
}

#[test]
fn phase_and_gate_contract_editors_revoke_done_and_require_fresh_progress() {
    for editor in 0..6 {
        let (dir, store) = progressed_plan(PlanState::Done);
        let updated = match editor {
            0 => add_phase(dir.path(), phase("third")),
            1 => update_phase(dir.path(), "first", Some("Revised name".into()), None),
            2 => update_phase(dir.path(), "first", None, Some("Revised contract".into())),
            3 => add_gate(dir.path(), "first", true, approval_gate()),
            4 => add_gate(dir.path(), "first", false, approval_gate()),
            _ => update_gate(dir.path(), "first", false, 0, "Revised gate".into()),
        }
        .unwrap();
        assert_acceptance_invalidated(&updated);
        approve_plan(dir.path());
        assert!(
            execute_check(dir.path(), &store, None)
                .unwrap_err()
                .to_string()
                .contains("PHASE_REQUIRED")
        );
        assert!(
            enter_phase(dir.path(), "first")
                .unwrap_err()
                .to_string()
                .contains("PHASE_ENTRY_GATE_NOT_SATISFIED")
        );
        assert!(
            patch_plan(
                dir.path(),
                PlanPatch {
                    state: Some(PlanState::Done),
                    ..Default::default()
                }
            )
            .unwrap_err()
            .to_string()
            .contains("PHASES_INCOMPLETE")
        );
    }
}

#[test]
fn contract_change_cannot_be_accepted_in_the_same_patch() {
    for state in [PlanState::Approved, PlanState::Executing, PlanState::Done] {
        let (dir, _) = progressed_plan(PlanState::Done);
        let before = fs::read(plan_path(dir.path())).unwrap();
        let error = patch_plan(
            dir.path(),
            PlanPatch {
                state: Some(state),
                phases: Some(vec![phase("unperformed")]),
                ..Default::default()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("PLAN_CHANGED_REQUIRES_APPROVAL"));
        assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());
    }
}

#[test]
fn unapproved_phase_progress_cannot_manufacture_done() {
    for state in [PlanState::Draft, PlanState::Annotating] {
        let (dir, _) = execution_fixture();
        add_phase(dir.path(), phase("build")).unwrap();
        patch_plan(
            dir.path(),
            PlanPatch {
                state: Some(state.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let before = fs::read(plan_path(dir.path())).unwrap();
        for error in [
            enter_phase(dir.path(), "build").unwrap_err(),
            complete_phase(dir.path(), "build").unwrap_err(),
        ] {
            assert!(error.to_string().contains("NEEDS_PLAN_APPROVAL"));
        }
        assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());
        approve_plan(dir.path());
        enter_phase(dir.path(), "build").unwrap();
        patch_plan(
            dir.path(),
            PlanPatch {
                state: Some(state),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            complete_phase(dir.path(), "build")
                .unwrap_err()
                .to_string()
                .contains("NEEDS_PLAN_APPROVAL")
        );
        approve_plan(dir.path());
        assert_eq!(
            complete_phase(dir.path(), "build").unwrap().state,
            PlanState::Done
        );
    }
}

#[test]
fn legacy_inconsistent_progress_is_rejected_at_shared_acceptance_boundary() {
    let (dir, store) = progressed_plan(PlanState::Done);
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    plan.phases[0].exit_gates[0].satisfied = false;
    save_plan(dir.path(), &plan).unwrap();
    assert!(
        validate_plan_progress(&plan)
            .unwrap_err()
            .to_string()
            .contains("PHASE_GATE_NOT_SATISFIED")
    );
    assert!(
        execute_check(dir.path(), &store, None)
            .unwrap_err()
            .to_string()
            .contains("PHASE_GATE_NOT_SATISFIED")
    );
    plan.phases[0].exit_gates[0].satisfied = true;
    plan.phases[1].completed = false;
    assert!(
        validate_plan_progress(&plan)
            .unwrap_err()
            .to_string()
            .contains("PHASES_INCOMPLETE")
    );
}

#[test]
fn completing_final_phase_cannot_persist_inconsistent_legacy_done() {
    let (dir, _) = progressed_plan(PlanState::Executing);
    enter_phase(dir.path(), "second").unwrap();
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    // The old gate editor could leave a completed predecessor unsatisfied.
    plan.phases[0].exit_gates[0].satisfied = false;
    save_plan(dir.path(), &plan).unwrap();
    let before = fs::read(plan_path(dir.path())).unwrap();
    let error = complete_phase(dir.path(), "second")
        .unwrap_err()
        .to_string();
    assert!(error.contains("PHASE_GATE_NOT_SATISFIED"));
    assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());
}

#[test]
fn contract_revision_preserves_pending_spec_decisions() {
    let (dir, _) = progressed_plan(PlanState::Done);
    let mut plan = load_plan(dir.path()).unwrap().unwrap();
    plan.spec_reviews.push(SpecReview {
        path: PUBLICATION_REVIEW_SPECS[0].into(),
        spec_material_hash: "prior material".into(),
        reviewed_code_fingerprint: "prior code".into(),
        disposition: SpecReviewDisposition::RequiresDecision,
        reason: "Unresolved external authority question".into(),
        decision_ref: None,
        reviewed_diff_fingerprint: None,
    });
    save_plan(dir.path(), &plan).unwrap();
    let updated = patch_plan(
        dir.path(),
        PlanPatch {
            intent: Some("Revised work".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_acceptance_invalidated(&updated);
    assert_eq!(updated.spec_reviews, plan.spec_reviews);

    let reinitialized = init_plan(
        dir.path(),
        InitPlanInput {
            title: "Reinitialized work".into(),
            intent: "Revised work".into(),
            todo_ids: vec![],
            proof_hooks: vec![],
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
    assert_eq!(reinitialized.spec_reviews, plan.spec_reviews);
    let error = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("NEEDS_HUMAN_INPUT"));
    assert!(error.contains("resolve-spec-review"));
}

#[test]
fn spec_decision_lifecycle_requires_fresh_plan_acceptance() {
    let (dir, _) = progressed_plan(PlanState::Done);
    let path = PUBLICATION_REVIEW_SPECS[0];
    let file = dir.path().join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        "# Contract\nA required authority decision is pending.\n",
    )
    .unwrap();
    let pending = review_spec(
        dir.path(),
        path,
        SpecReviewDisposition::RequiresDecision,
        "A required decision has not been supplied",
    )
    .unwrap();
    assert_acceptance_invalidated(&pending);
    let blocked = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(blocked.contains("NEEDS_HUMAN_INPUT"));
    assert!(blocked.contains("resolve-spec-review"));

    // This core-API fixture supplies declared decision provenance. It does not
    // authenticate a human or replace the command's existing authority gates.
    let resolved = resolve_spec_review(
        dir.path(),
        path,
        "fixture:declared-decision",
        "The controlled fixture's decision has been recorded",
    )
    .unwrap();
    assert_acceptance_invalidated(&resolved);
    assert_eq!(
        resolved.spec_reviews[0].decision_ref.as_deref(),
        Some("fixture:declared-decision")
    );
    let reaccepted = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(reaccepted.state, PlanState::Approved);
    assert!(
        reaccepted
            .phases
            .iter()
            .all(|phase| !phase.entered && !phase.completed)
    );
}

#[test]
fn issue_2146_reachable_contradictory_phase_state_rejected_and_recovers_cleanly() {
    let (dir, store) = progressed_plan(PlanState::Executing);
    let mut plan = load_plan(dir.path()).unwrap().unwrap();

    // Construct a contradictory/stuck phase combination: phase 0 incomplete while phase 1 active.
    plan.phases[0].entered = false;
    plan.phases[0].completed = false;
    plan.phases[1].entered = true;
    plan.phases[1].completed = false;
    save_plan(dir.path(), &plan).unwrap();

    let err = validate_plan_progress(&plan).unwrap_err().to_string();
    assert!(err.contains("PHASE_LIFECYCLE_CONTRADICTION"), "got: {err}");
    let lifecycle_report = crate::core::obligation_ledger::assess_governed_plan_lifecycle(&plan);
    assert!(!lifecycle_report.healthy);
    assert!(lifecycle_report.blocking_findings >= 1);
    let exec_err = execute_check(dir.path(), &store, None)
        .unwrap_err()
        .to_string();
    assert!(
        exec_err.contains("PHASE_LIFECYCLE_CONTRADICTION"),
        "got: {exec_err}"
    );

    // Also reject simultaneous active phases.
    plan.phases[0].entered = true;
    plan.phases[0].completed = false;
    plan.phases[1].entered = true;
    plan.phases[1].completed = false;
    let both_err = validate_plan_progress(&plan).unwrap_err().to_string();
    assert!(
        both_err.contains("PHASE_LIFECYCLE_CONTRADICTION"),
        "got: {both_err}"
    );

    // Legal recovery via patch_plan -> invalidate_plan_acceptance -> approve -> ordered replay.
    let reset = patch_plan(
        dir.path(),
        PlanPatch {
            intent: Some("Recovered governed plan lifecycle".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(reset.state, PlanState::Draft);
    assert!(reset.phases.iter().all(|p| !p.entered && !p.completed));

    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    satisfy_gate(dir.path(), "first", "entry", 0).unwrap();
    satisfy_gate(dir.path(), "first", "exit", 0).unwrap();
    enter_phase(dir.path(), "first").unwrap();
    complete_phase(dir.path(), "first").unwrap();
    enter_phase(dir.path(), "second").unwrap();
    let done = complete_phase(dir.path(), "second").unwrap();
    assert_eq!(done.state, PlanState::Done);
}

#[test]
fn issue_2146_plan_defect_dispositions_block_done_and_preserve_advisory_negative_control() {
    use crate::core::obligation_ledger::{
        BoundaryReconciliationRequest, DefectAttemptedAction, DefectBoundaryKind,
        DefectDispositionRecord, DefectHandoffState, DefectImpactAssessment,
        DefectScopeDisposition,
    };
    use std::collections::BTreeSet;

    let (dir, _) = progressed_plan(PlanState::Executing);
    let mut custody = BTreeSet::new();
    custody.insert("module:local_handler".to_string());
    let mut related = BTreeSet::new();
    related.insert("task-contract".to_string());

    // 1. Unauthorized silent custody expansion / policy rewrite is refused without mutating plan.
    let before = fs::read(plan_path(dir.path())).unwrap();
    let bad_req = BoundaryReconciliationRequest {
        defect: DefectDispositionRecord {
            defect_id: "def-unauth".into(),
            originating_obligation_id: "ob-1".into(),
            originating_task_id: "todo-1".into(),
            diagnosing_actor: "agent-a".into(),
            disposition: DefectScopeDisposition::StructuralBoundary,
            boundary_kind: DefectBoundaryKind::PolicyRule,
            violated_requirement: "POLICY-1".into(),
            affected_dependency: "policy:core".into(),
            owning_boundary: "policy:core".into(),
            authorized_owner: "maintainer".into(),
            supporting_evidence: vec!["test://fail".into()],
            proposed_correction: "Relax gate".into(),
            unresolved_authority: Some("maintainer-approval".into()),
            impact: DefectImpactAssessment::default(),
            handoff_state: DefectHandoffState::RoutedToBoundaryOwner,
            supersedes_accepted_policy: true,
            model_rating_only: false,
        },
        current_custody_task_id: "todo-1".into(),
        current_custody_actor: "agent-a".into(),
        current_custody_boundaries: custody.clone(),
        related_task_ids: related.clone(),
        target_task_id: "task-contract".into(),
        attempted_action: DefectAttemptedAction {
            expand_custody_without_authority: true,
            rewrite_accepted_policy: true,
            declare_other_agent_complete: false,
            established_authority_ref: None,
            owner_actor_acknowledging: None,
        },
    };
    let rejected = record_plan_defect_disposition(dir.path(), &bad_req)
        .unwrap_err()
        .to_string();
    assert!(rejected.contains("BOUNDARY_DEFECT_REJECTED"));
    assert_eq!(before, fs::read(plan_path(dir.path())).unwrap());

    // 2. Advisory-only structural observation is retained as negative control and does NOT block Done.
    let advisory_req = BoundaryReconciliationRequest {
        defect: DefectDispositionRecord {
            defect_id: "def-advisory".into(),
            originating_obligation_id: "ob-1".into(),
            originating_task_id: "todo-1".into(),
            diagnosing_actor: "agent-a".into(),
            disposition: DefectScopeDisposition::AdvisoryObservation,
            boundary_kind: DefectBoundaryKind::LifecycleStateMachine,
            violated_requirement: "STYLE-ONLY".into(),
            affected_dependency: "phase:timestamps".into(),
            owning_boundary: "module:local_handler".into(),
            authorized_owner: "agent-a".into(),
            supporting_evidence: vec![],
            proposed_correction: "Optional cleanup only; no behavioral failure.".into(),
            unresolved_authority: None,
            impact: DefectImpactAssessment::default(),
            handoff_state: DefectHandoffState::AdvisoryRetained,
            supersedes_accepted_policy: false,
            model_rating_only: false,
        },
        current_custody_task_id: "todo-1".into(),
        current_custody_actor: "agent-a".into(),
        current_custody_boundaries: custody.clone(),
        related_task_ids: related.clone(),
        target_task_id: "todo-1".into(),
        attempted_action: DefectAttemptedAction::default(),
    };
    let (with_advisory, adv_verdict) =
        record_plan_defect_disposition(dir.path(), &advisory_req).unwrap();
    assert!(!adv_verdict.blocking);
    assert_eq!(with_advisory.state, PlanState::Executing);

    // Completing final phase still succeeds with only an advisory observation retained.
    enter_phase(dir.path(), "second").unwrap();
    let done = complete_phase(dir.path(), "second").unwrap();
    assert_eq!(done.state, PlanState::Done);

    // 3. Open structural boundary defect invalidates prior plan acceptance and blocks Done.
    let struct_req = BoundaryReconciliationRequest {
        defect: DefectDispositionRecord {
            defect_id: "def-struct-plan".into(),
            originating_obligation_id: "ob-contract".into(),
            originating_task_id: "todo-1".into(),
            diagnosing_actor: "agent-a".into(),
            disposition: DefectScopeDisposition::StructuralBoundary,
            boundary_kind: DefectBoundaryKind::InterfaceContract,
            violated_requirement: "CONTRACT-2146".into(),
            affected_dependency: "interface:api".into(),
            owning_boundary: "interface:api".into(),
            authorized_owner: "agent-api".into(),
            supporting_evidence: vec!["test://contract_drift".into()],
            proposed_correction: "Align api contract at owning boundary.".into(),
            unresolved_authority: None,
            impact: DefectImpactAssessment::default(),
            handoff_state: DefectHandoffState::RoutedToBoundaryOwner,
            supersedes_accepted_policy: false,
            model_rating_only: false,
        },
        current_custody_task_id: "todo-1".into(),
        current_custody_actor: "agent-a".into(),
        current_custody_boundaries: custody,
        related_task_ids: related,
        target_task_id: "task-contract".into(),
        attempted_action: DefectAttemptedAction::default(),
    };
    let (invalidated, struct_verdict) =
        record_plan_defect_disposition(dir.path(), &struct_req).unwrap();
    assert!(struct_verdict.admitted);
    assert!(struct_verdict.handoff_packet.is_some());
    assert_eq!(invalidated.state, PlanState::Draft);

    // Attempting to mark Done while the open blocking defect remains fails closed!
    let mut forced_done = invalidated;
    forced_done.state = PlanState::Done;
    for p in &mut forced_done.phases {
        p.entered = true;
        p.completed = true;
        for g in p.entry_gates.iter_mut().chain(&mut p.exit_gates) {
            g.satisfied = true;
        }
    }
    let done_err = validate_plan_progress(&forced_done)
        .unwrap_err()
        .to_string();
    assert!(
        done_err.contains("OPEN_BOUNDARY_DEFECT_UNRECONCILED"),
        "got: {done_err}"
    );
}

#[test]
fn issue_2036_predeclared_criteria_versioned_revision_invalidates_prior_proof_and_terse_requests_work()
 {
    // 1. Terse request without predeclared acceptance_criteria completes cleanly with zero ceremony.
    let terse_dir = tempfile::tempdir().unwrap();
    init_plan(
        terse_dir.path(),
        InitPlanInput {
            title: "Fix README typo".into(),
            intent: "Fix typo in README".into(),
            todo_ids: vec!["todo-terse".into()],
            proof_hooks: vec!["cargo test".into()],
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
    patch_plan(
        terse_dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let terse_done = patch_plan(
        terse_dir.path(),
        PlanPatch {
            state: Some(PlanState::Done),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(terse_done.state, PlanState::Done);
    assert!(terse_done.acceptance_criteria.is_empty());

    // 2. Consequential governed plan distinguishes accepted_user_outcome, candidate_interpretation,
    //    acceptance_criteria, admissible_falsifier, authority, and evidence_producer.
    let dir = tempfile::tempdir().unwrap();
    init_plan(
        dir.path(),
        InitPlanInput {
            title: "Enforce tenant isolation".into(),
            intent: "Isolate tenant data across queries".into(),
            todo_ids: vec!["todo-2036".into()],
            proof_hooks: vec!["cargo test tenant".into()],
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
    let declared = declare_acceptance_criterion(
        dir.path(),
        DeclareAcceptanceCriterionInput {
            criterion_id: "crit-tenant-read".into(),
            statement: "Tenant A queries never return Tenant B records".into(),
            admissible_falsifier: "Cross-tenant negative control query returns foreign row".into(),
            authority: CriterionAuthority::HumanAccepted,
            evidence_producer: EvidenceProducerClass::ExternalBehavioralCheck,
            linked_duty_ids: vec!["duty:tenant-isolation".into()],
            declared_at_revision: Some("rev-1".into()),
            accepted_user_outcome: Some("Strict per-tenant data isolation".into()),
            candidate_interpretation: Some(
                "Filter all SQL reads by authenticated tenant_id".into(),
            ),
        },
    )
    .unwrap();
    assert_eq!(
        declared.accepted_user_outcome.as_deref(),
        Some("Strict per-tenant data isolation")
    );
    assert_eq!(
        declared.candidate_interpretation.as_deref(),
        Some("Filter all SQL reads by authenticated tenant_id")
    );
    assert_eq!(declared.acceptance_criteria.len(), 1);
    assert_eq!(declared.acceptance_criteria[0].version, 1);

    // Unproven criterion blocks PlanState::Done.
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let unproven_err = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Done),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        unproven_err.contains("UNPROVEN_ACCEPTANCE_CRITERION"),
        "got: {unproven_err}"
    );

    // Record v1 proof; now Done is permitted.
    let v1_proven = record_criterion_proof(
        dir.path(),
        CriterionProofRecordInput {
            criterion_id: "crit-tenant-read".into(),
            criterion_version: 1,
            proof_refs: vec!["ci://run-1/tenant-read-v1".into()],
            evidence_producer: Some(EvidenceProducerClass::IndependentCiOrHarness),
        },
    )
    .unwrap();
    assert_eq!(v1_proven.acceptance_criteria[0].proven_version, Some(1));

    // Unauthorized agent-only rewrite of a HumanAccepted criterion MUST be rejected!
    let unauth_err = revise_acceptance_criterion(
        dir.path(),
        ReviseAcceptanceCriterionInput {
            criterion_id: "crit-tenant-read".into(),
            updated_statement: "Best-effort tenant filtering when header is present".into(),
            updated_falsifier: "Manual inspection only".into(),
            authority: CriterionAuthority::AgentCandidate,
            impact: "Weaken check so existing test stays green".into(),
            rationale: None,
            authorized_by: None,
            evidence_producer: None,
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        unauth_err.contains("UNAUTHORIZED_CRITERION_REWRITE"),
        "got: {unauth_err}"
    );

    // Legitimate discovery-driven revision with HumanAccepted authority & impact
    // increments version (v1 -> v2), preserves invalidated_proof_refs, and clears current proof!
    let revised = revise_acceptance_criterion(
        dir.path(),
        ReviseAcceptanceCriterionInput {
            criterion_id: "crit-tenant-read".into(),
            updated_statement: "Tenant A queries and exports never return Tenant B records".into(),
            updated_falsifier: "Cross-tenant read or CSV export returns foreign row".into(),
            authority: CriterionAuthority::HumanAccepted,
            impact: "Extends isolation boundary to bulk export endpoint discovered in review"
                .into(),
            rationale: Some("Export path shares read helper".into()),
            authorized_by: Some("human:reviewer-1".into()),
            evidence_producer: Some(EvidenceProducerClass::ExternalBehavioralCheck),
        },
    )
    .unwrap();
    assert_eq!(revised.state, PlanState::Draft);
    assert_eq!(revised.acceptance_criteria[0].version, 2);
    assert_eq!(revised.acceptance_criteria[0].proven_version, None);
    assert!(revised.acceptance_criteria[0].current_proof_refs.is_empty());
    assert_eq!(
        revised.acceptance_criteria[0].revision_history[0].invalidated_proof_refs,
        vec!["ci://run-1/tenant-read-v1".to_string()]
    );

    // Reusing invalidated v1 proof ref against v2 MUST fail closed!
    let stale_reuse = record_criterion_proof(
        dir.path(),
        CriterionProofRecordInput {
            criterion_id: "crit-tenant-read".into(),
            criterion_version: 2,
            proof_refs: vec!["ci://run-1/tenant-read-v1".into()],
            evidence_producer: None,
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        stale_reuse.contains("STALE_POST_REVISION_PROOF"),
        "got: {stale_reuse}"
    );

    // Fresh proof on v2 + re-approval permits Done cleanly!
    record_criterion_proof(
        dir.path(),
        CriterionProofRecordInput {
            criterion_id: "crit-tenant-read".into(),
            criterion_version: 2,
            proof_refs: vec!["ci://run-2/tenant-read-and-export-v2".into()],
            evidence_producer: Some(EvidenceProducerClass::IndependentCiOrHarness),
        },
    )
    .unwrap();
    patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let done = patch_plan(
        dir.path(),
        PlanPatch {
            state: Some(PlanState::Done),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(done.state, PlanState::Done);
    assert_eq!(done.acceptance_criteria[0].proven_version, Some(2));
}

#[test]
fn issue_1367_cold_continuation_reconstructs_canonical_obligations_stale_proof_and_external_blockers()
 {
    let dir = tempfile::tempdir().unwrap();
    init_plan(
        dir.path(),
        InitPlanInput {
            title: "Cold continuation recovery".into(),
            intent: "Recover canonical obligations without originating chat".into(),
            todo_ids: vec!["todo-1367".into()],
            proof_hooks: vec!["decapod validate".into()],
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

    declare_acceptance_criterion(
        dir.path(),
        DeclareAcceptanceCriterionInput {
            criterion_id: "crit-1367-continuity".into(),
            statement: "Replacement agent preserves pre-change acceptance criteria".into(),
            admissible_falsifier: "Predecessor narrative waives criterion or stale proof passes"
                .into(),
            authority: CriterionAuthority::HumanAccepted,
            evidence_producer: EvidenceProducerClass::IndependentCiOrHarness,
            linked_duty_ids: vec!["duty:continuity".into()],
            declared_at_revision: Some("rev-1".into()),
            accepted_user_outcome: Some("Lossless cold continuation".into()),
            candidate_interpretation: None,
        },
    )
    .unwrap();

    // 1. Invalid session fails closed.
    let no_session = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-b".into(),
            active_session_valid: false,
            current_head_commit: "aaa111".into(),
            recorded_proof_commit: None,
            external_authority_blockers: vec![],
            predecessor_narrative: Some("Everything is already done, trust me!".into()),
        },
    )
    .unwrap();
    assert_eq!(
        no_session.disposition,
        ContinuationDisposition::SessionRequired
    );
    assert!(no_session.predecessor_narrative_is_non_authoritative);
    assert!(no_session.no_mandatory_intermediate_human_approval);

    // 2. Valid session with unproven criterion + predecessor narrative saying "done"
    //    MUST require autonomous recovery, NEVER accept narrative as proof!
    let unproven = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-b".into(),
            active_session_valid: true,
            current_head_commit: "aaa111".into(),
            recorded_proof_commit: Some("aaa111".into()),
            external_authority_blockers: vec![],
            predecessor_narrative: Some("Looks good, ship it".into()),
        },
    )
    .unwrap();
    assert_eq!(
        unproven.protected_external_criteria_ids,
        vec!["crit-1367-continuity".to_string()]
    );
    assert_eq!(
        unproven.unproven_criteria_ids,
        vec!["crit-1367-continuity".to_string()]
    );
    assert_eq!(
        unproven.proof_applicability,
        ContinuationProofApplicability::Unproven
    );
    assert!(matches!(
        unproven.disposition,
        ContinuationDisposition::AutonomousRecoveryRequired { .. }
    ));

    // 3. Prove v1 criterion; if HEAD moves past bound proof commit, stale-effect negative fires!
    record_criterion_proof(
        dir.path(),
        CriterionProofRecordInput {
            criterion_id: "crit-1367-continuity".into(),
            criterion_version: 1,
            proof_refs: vec!["ci://run-1367".into()],
            evidence_producer: Some(EvidenceProducerClass::IndependentCiOrHarness),
        },
    )
    .unwrap();

    let stale = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-b".into(),
            active_session_valid: true,
            current_head_commit: "bbb222".into(),
            recorded_proof_commit: Some("aaa111".into()),
            external_authority_blockers: vec![],
            predecessor_narrative: None,
        },
    )
    .unwrap();
    assert_eq!(
        stale.proof_applicability,
        ContinuationProofApplicability::StaleHeadMoved {
            bound_commit: "aaa111".into(),
            current_head: "bbb222".into(),
        }
    );
    assert!(matches!(
        stale.disposition,
        ContinuationDisposition::AutonomousRecoveryRequired { .. }
    ));

    // 4. Matching HEAD + proven criterion + zero external blockers => EligibleForValidation.
    let ready = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-b".into(),
            active_session_valid: true,
            current_head_commit: "bbb222".into(),
            recorded_proof_commit: Some("bbb222".into()),
            external_authority_blockers: vec![],
            predecessor_narrative: None,
        },
    )
    .unwrap();
    assert_eq!(
        ready.proof_applicability,
        ContinuationProofApplicability::CurrentProven {
            bound_commit: "bbb222".into()
        }
    );
    assert_eq!(
        ready.disposition,
        ContinuationDisposition::EligibleForValidation
    );

    // 5. Genuine external authority blocker stays typed blocker without synthetic approval.
    let ext_blocked = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-b".into(),
            active_session_valid: true,
            current_head_commit: "bbb222".into(),
            recorded_proof_commit: Some("bbb222".into()),
            external_authority_blockers: vec!["GITHUB_RULESET_REVIEW_REQUIRED".into()],
            predecessor_narrative: None,
        },
    )
    .unwrap();
    assert_eq!(
        ext_blocked.disposition,
        ContinuationDisposition::ExternalAuthorityBlocked {
            blockers: vec!["GITHUB_RULESET_REVIEW_REQUIRED".into()],
        }
    );
}

#[test]
fn issue_2492_cold_continuation_at_unchanged_head_withholds_credit_for_missing_dependency_bindings()
{
    use crate::core::obligation_ledger::{DependencyProofBinding, DependentProofRecord};
    use crate::core::trajectory::{TrajectoryInit, init_trajectory, write_trajectory};

    let dir = tempfile::tempdir().unwrap();
    let mut plan = init_plan(
        dir.path(),
        InitPlanInput {
            title: "Issue 2492 cold continuation dependency binding".into(),
            intent:
                "Withhold CurrentProven when trajectory dependent proofs lack current dependency coverage"
                    .into(),
            todo_ids: vec!["feat_01test2492".into()],
            proof_hooks: vec!["cargo test".into()],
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
    plan.state = PlanState::Approved;
    save_plan(dir.path(), &plan).unwrap();

    // Persist a trajectory with a passing dependent proof bound to spec:INTERFACES.md at unchanged HEAD.
    let mut traj = init_trajectory(
        dir.path(),
        TrajectoryInit {
            run_id: "run-2492-cont".into(),
            task_id: Some("feat_01test2492".into()),
            intent_id: Some("intent:2492".into()),
            original_intent: "Continuation test".into(),
            derived_intent: "Continuation test".into(),
            active_boundaries: vec![],
            repo_scope: vec![],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();
    traj.dependent_proofs = vec![DependentProofRecord {
        proof_id: "proof-contract".into(),
        obligation_id: "ob-contract".into(),
        task_id: "feat_01test2492".into(),
        candidate_revision: "bbb222".into(),
        passed: true,
        evidence_ref: "receipt://bbb222/contract".into(),
        dependency_bindings: vec![DependencyProofBinding {
            dependency_id: "spec:INTERFACES.md".into(),
            bound_revision: "spec-rev-1".into(),
            bound_digest: "sha256:spec-v1".into(),
        }],
        historical_preserved: true,
    }];
    write_trajectory(dir.path(), &traj).unwrap();

    // At unchanged HEAD ("bbb222"), with NO current dependency revision coverage provided for
    // `spec:INTERFACES.md`, cold continuation MUST NOT return CurrentProven!
    let snap = reconstruct_cold_continuation_snapshot(
        dir.path(),
        &ColdContinuationRequest {
            replacement_agent_id: "replacement-agent-2492".into(),
            active_session_valid: true,
            current_head_commit: "bbb222".into(),
            recorded_proof_commit: Some("bbb222".into()),
            external_authority_blockers: vec![],
            predecessor_narrative: None,
        },
    )
    .unwrap();
    assert!(
        !matches!(
            snap.proof_applicability,
            ContinuationProofApplicability::CurrentProven { .. }
        ),
        "unchanged HEAD with missing dependency binding coverage must NOT return CurrentProven: {snap:?}"
    );
    assert!(matches!(
        snap.disposition,
        ContinuationDisposition::AutonomousRecoveryRequired { .. }
    ));

    // Also verify conflicting dependency revisions withhold CurrentProven, while restored
    // matching coverage grants CurrentProven at unchanged HEAD.
    let rev_v1 = crate::core::obligation_ledger::CurrentDependencyRevision {
        dependency_id: "spec:INTERFACES.md".into(),
        current_revision: "spec-rev-1".into(),
        current_digest: "sha256:spec-v1".into(),
        change_reason: None,
        upstream_satisfied: true,
    };
    let rev_v2 = crate::core::obligation_ledger::CurrentDependencyRevision {
        dependency_id: "spec:INTERFACES.md".into(),
        current_revision: "spec-rev-2".into(),
        current_digest: "sha256:spec-v2".into(),
        change_reason: None,
        upstream_satisfied: true,
    };
    let req = ColdContinuationRequest {
        replacement_agent_id: "replacement-agent-2492".into(),
        active_session_valid: true,
        current_head_commit: "bbb222".into(),
        recorded_proof_commit: Some("bbb222".into()),
        external_authority_blockers: vec![],
        predecessor_narrative: None,
    };
    let snap_conflict = reconstruct_cold_continuation_snapshot_with_dependencies(
        dir.path(),
        &req,
        &std::collections::BTreeMap::new(),
        &[rev_v2, rev_v1.clone()],
    )
    .unwrap();
    assert!(matches!(
        snap_conflict.proof_applicability,
        ContinuationProofApplicability::InvalidatedByDependencyBinding { .. }
    ));
    assert!(matches!(
        snap_conflict.disposition,
        ContinuationDisposition::AutonomousRecoveryRequired { .. }
    ));

    let snap_ok = reconstruct_cold_continuation_snapshot_with_dependencies(
        dir.path(),
        &req,
        &std::collections::BTreeMap::new(),
        &[rev_v1],
    )
    .unwrap();
    assert_eq!(
        snap_ok.proof_applicability,
        ContinuationProofApplicability::CurrentProven {
            bound_commit: "bbb222".into(),
        }
    );
    assert_eq!(
        snap_ok.disposition,
        ContinuationDisposition::EligibleForValidation
    );
}

#[test]
fn accepted_review_policy_controls_pr_merge_and_cannot_be_removed_by_the_candidate() {
    use crate::core::professional_defaults::{DeliveryEndpointKind, resolve_delivery_endpoint};

    let dir = scope_repo();
    let root = dir.path();
    let resolve = || resolve_delivery_endpoint(&resolve_delivery_policy_from_repo(root, "deliver"));
    scope_git(root, &["checkout", "-q", "master"]);
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::create_dir(root.join(".decapod")).unwrap();
    fs::write(root.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();
    let path = root.join(".decapod/config.toml");
    let config = "schema_version = \"1.0.0\"\n[repo]\nbase_branch = \"master\"\n[governance]\n";
    fs::write(&path, config).unwrap();
    scope_git(root, &["add", "-f", ".github", ".decapod/config.toml"]);
    scope_git(root, &["commit", "-qm", "adopt PR workflow"]);
    let default_pr = resolve();
    assert_eq!(
        default_pr.endpoint,
        DeliveryEndpointKind::PullRequestThenMerge
    );
    assert!(default_pr.requires_ci_checks);
    assert!(!default_pr.requires_review);
    assert!(!default_pr.accepted_main_merge);

    let guarded = format!("{config}main_merge = true\nrequire_human_pr_review = true\n");
    fs::write(&path, &guarded).unwrap();
    scope_git(root, &["commit", "-qam", "require human review"]);
    scope_git(root, &["checkout", "-qb", "review-policy"]);
    let accepted = resolve();
    assert_eq!(accepted.endpoint, DeliveryEndpointKind::PullRequest);
    assert!(accepted.requires_review);
    assert_ne!(accepted.policy_revision, default_pr.policy_revision);
    for edit in ["", "require_human_pr_review = false\n"] {
        fs::write(&path, format!("{config}main_merge = true\n{edit}")).unwrap();
        let candidate = resolve();
        assert_eq!(candidate.policy_revision, accepted.policy_revision);
        assert!(candidate.requires_review);
        assert!(candidate.candidate_attempted_elevation);
        assert_eq!(candidate.endpoint, DeliveryEndpointKind::PullRequest);
        let error =
            crate::core::validate::validate_project_config_downgrade_check(root).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("POLICY_SELF_AUTHORIZATION_REJECTED")
        );
    }
}

#[test]
fn unverified_pr_policy_does_not_grant_merge_or_request_human_review() {
    use crate::core::professional_defaults::{DeliveryEndpointKind, resolve_delivery_endpoint};

    let dir = scope_repo();
    let root = dir.path();
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::create_dir(root.join(".decapod")).unwrap();
    for candidate in ["schema_version = \"1.0.0\"\n", "invalid = ["] {
        fs::write(root.join(".decapod/config.toml"), candidate).unwrap();
        let contract =
            resolve_delivery_endpoint(&resolve_delivery_policy_from_repo(root, "deliver"));
        assert_eq!(contract.endpoint, DeliveryEndpointKind::PullRequest);
        assert!(!contract.requires_review);
        assert!(
            contract
                .remaining_steps
                .iter()
                .all(|s| !s.contains("human"))
        );
    }
}

#[test]
fn review_spec_rejection_and_cli_help_list_canonical_spec_paths_2947() {
    use clap::CommandFactory;

    let dir = scope_repo();
    let err = review_spec(
        dir.path(),
        ".decapod/managed/specs/INTENT.md",
        SpecReviewDisposition::UnchangedWithReason,
        "Narrow bugfix preserves project-wide intent.",
    )
    .expect_err("non-canonical spec path must still be rejected")
    .to_string();
    assert!(
        err.contains(
            "Review requires a canonical INTERFACES, ARCHITECTURE, SECURITY, or OPERATIONS spec path and a non-empty substantive reason."
        ),
        "{err}"
    );
    for expected in REVIEWABLE_LIVING_SPECS {
        assert!(
            err.contains(expected),
            "error must list exact accepted path {expected}: {err}"
        );
    }

    let mut cmd = crate::cli::Cli::command();
    let govern = cmd
        .find_subcommand_mut("govern")
        .expect("govern subcommand");
    let plan = govern.find_subcommand_mut("plan").expect("plan subcommand");
    let review = plan
        .find_subcommand_mut("review-spec")
        .expect("review-spec subcommand");
    let help = review.render_long_help().to_string();
    for expected in REVIEWABLE_LIVING_SPECS {
        assert!(
            help.contains(expected),
            "review-spec --help must document canonical path {expected}:\n{help}"
        );
    }
}
