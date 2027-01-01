// Moved from src/decapod/core/trajectory.rs
use super::*;
use tempfile::tempdir;

#[test]
fn legacy_task_scope_reconciliation_preserves_history_and_revokes_acceptance() {
    use crate::core::{
        db, governance_document,
        store::{Store, StoreKind},
        todo,
    };
    use crate::plan_governance::{self, PlanPatch, PlanState};
    let temp = tempdir().unwrap();
    let root = temp.path();
    let raw = r#"paths:["src/a,b.rs","tests/x.rs",".decapod/managed/specs"]"#;
    trajectory_git(root, &["init", "-b", "main"]);
    trajectory_git(root, &["config", "user.name", "Scope fixture"]);
    trajectory_git(root, &["config", "user.email", "scope@example.invalid"]);
    fs::write(
        root.join(".gitignore"),
        ".decapod/data/\n.decapod/managed/governance-document.lock\n",
    )
    .unwrap();
    governance_document::migrate(root).unwrap();
    trajectory_git(root, &["add", "."]);
    trajectory_git(
        root,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "accepted source",
        ],
    );
    trajectory_git(root, &["checkout", "-b", "agent/scope/task_scope"]);
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    todo::initialize_todo_db(&store.root).unwrap();
    let conn = db::db_connect(&todo::todo_db_path(&store.root).to_string_lossy()).unwrap();
    conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,revision) VALUES('task_scope','scope','Preserve explicit scope','open','1Z','1Z',?1,?2,1)", db::params![root.to_string_lossy().as_ref(),raw]).unwrap();
    drop(conn);
    let context = governance_document::BranchWorkContext {
        title: "Scope fixture".into(),
        intent: "Preserve original task and scope".into(),
        todo_ids: vec!["task_scope".into()],
        scope: vec![raw.into()],
    };
    governance_document::initialize_workbranch(root, "main", Some(&context)).unwrap();
    plan_governance::patch_plan(
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    let old = load_trajectory_cookie(root).unwrap().unwrap();
    record_trajectory(
        root,
        &old.run_id,
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "prior-negative".into(),
                status: TrajectoryCheckStatus::Failed,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    // Seed the old comma-split projection after initializing with a valid declaration.
    let mut legacy = load_trajectory_cookie(root).unwrap().unwrap();
    let legacy_paths = raw
        .split(',')
        .map(|value| crate::core::path_policy::normalize_persisted_path(root, value.trim()))
        .collect::<Vec<_>>();
    legacy.repo_scope = legacy_paths.clone();
    legacy
        .custody
        .intents
        .get_mut(legacy.intent_id.as_ref().unwrap())
        .unwrap()
        .constraints = legacy_paths;
    let legacy = legacy.with_recomputed_hash().unwrap();
    governance_document::write_section(root, "trajectory", &serde_json::to_value(legacy).unwrap())
        .unwrap();
    let before = fs::read(root.join(TRAJECTORY_PATH)).unwrap();
    assert!(
        reconcile_task_scope_projection(root, "task_scope", raw)
            .unwrap_err()
            .to_string()
            .contains("ARCHIVE_REQUIRED")
    );
    assert_eq!(before, fs::read(root.join(TRAJECTORY_PATH)).unwrap());
    trajectory_git(root, &["add", "."]);
    trajectory_git(
        root,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "retain complete legacy journal",
        ],
    );
    let old = load_trajectory_cookie(root).unwrap().unwrap();
    reconcile_task_scope_projection(root, "task_scope", raw).unwrap();
    let new = load_trajectory_cookie(root).unwrap().unwrap();
    let canonical = crate::core::fleet_coord::declared_paths(raw)
        .unwrap()
        .unwrap();
    assert_eq!(new.repo_scope, canonical);
    let id = new.intent_id.as_ref().unwrap();
    assert_eq!(new.custody.intents[id].constraints, canonical);
    assert_eq!(new.original_intent, old.original_intent);
    assert_eq!(new.derived_intent, old.derived_intent);
    assert_eq!(new.checks, old.checks);
    assert!(new.custody.events.starts_with(&old.custody.events));
    assert_eq!(new.custody.events.len(), old.custody.events.len() + 1);
    assert_eq!(
        plan_governance::load_plan(root).unwrap().unwrap().state,
        PlanState::Draft
    );
    assert_eq!(
        todo::get_task(&store.root, "task_scope")
            .unwrap()
            .unwrap()
            .scope,
        raw
    );
    let repaired = fs::read(root.join(TRAJECTORY_PATH)).unwrap();
    reconcile_task_scope_projection(root, "task_scope", raw).unwrap();
    assert_eq!(repaired, fs::read(root.join(TRAJECTORY_PATH)).unwrap());

    // Independently changed constraints must survive a mixed legacy record.
    // This adversarial fixture goes through the typed canonical writer.
    let mut mixed = new.clone();
    mixed.repo_scope = old.repo_scope;
    mixed
        .custody
        .intents
        .get_mut(id)
        .unwrap()
        .constraints
        .push("independent requirement".into());
    let mixed = mixed.with_recomputed_hash().unwrap();
    governance_document::write_section(root, "trajectory", &serde_json::to_value(mixed).unwrap())
        .unwrap();
    let before = fs::read(root.join(TRAJECTORY_PATH)).unwrap();
    assert!(
        reconcile_task_scope_projection(root, "task_scope", raw)
            .unwrap_err()
            .to_string()
            .contains("AMBIGUOUS")
    );
    assert_eq!(before, fs::read(root.join(TRAJECTORY_PATH)).unwrap());
}

#[test]
fn same_lineage_append_is_atomic_and_prior_source_cannot_be_rewritten() {
    use crate::core::custody::{
        InstructionRevisionInput, RecordedInstructionKind, ReportedInstructionSource,
    };
    use crate::plan_governance::{self, InitPlanInput};
    let temp = tempdir().unwrap();
    let root = temp.path();
    plan_governance::init_plan(
        root,
        InitPlanInput {
            title: "Lineage".into(),
            intent: "Preserve origin".into(),
            todo_ids: vec![],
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
    let mut init = replacement_init("lineage");
    init.intent_id = Some("intent:lineage".into());
    let artifact = init_trajectory(root, init).unwrap();
    let before = artifact.custody.intents["intent:lineage"]
        .instruction_revision()
        .unwrap();
    let input = InstructionRevisionInput {
        revision_id: "C".into(),
        expected_revision: before,
        instruction: "A reported clarification".into(),
        source_claim: ReportedInstructionSource {
            source_ref: "fixture:C".into(),
            principal_claim: Some("principal-A".into()),
        },
        kind: RecordedInstructionKind::Clarification,
        supersedes: vec![],
        derived_intent: Some("A corrected interpretation".into()),
    };
    let appended = append_instruction(root, "lineage", input).unwrap();
    let stored = fs::read(root.join(TRAJECTORY_PATH)).unwrap();
    let mut truncated = appended.clone();
    truncated
        .custody
        .intents
        .get_mut("intent:lineage")
        .unwrap()
        .instruction_revisions
        .clear();
    let truncated = truncated.with_recomputed_hash().unwrap();
    assert!(write_trajectory(root, &truncated).is_err());
    let mut rewritten = appended.clone();
    rewritten
        .custody
        .intents
        .get_mut("intent:lineage")
        .unwrap()
        .instruction_revisions[0]
        .instruction = "forged source".into();
    assert!(write_trajectory(root, &rewritten.with_recomputed_hash().unwrap()).is_err());
    let mut spoofed = appended;
    spoofed
        .custody
        .intents
        .get_mut("intent:lineage")
        .unwrap()
        .instruction_origin
        .as_mut()
        .unwrap()
        .principal_claim = Some("authenticated-human-claim".into());
    assert!(
        write_trajectory(root, &spoofed.with_recomputed_hash().unwrap())
            .unwrap_err()
            .to_string()
            .contains("INTENT_ORIGIN_CONFLICT")
    );
    assert_eq!(stored, fs::read(root.join(TRAJECTORY_PATH)).unwrap());
}

fn trajectory_git(root: &Path, args: &[&str]) -> Vec<u8> {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .expect("run fixture git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn commit_trajectory_journal(root: &Path) {
    trajectory_git(root, &["init", "-b", "main"]);
    trajectory_git(root, &["add", ".decapod/governance.json"]);
    trajectory_git(
        root,
        &[
            "-c",
            "user.name=Trajectory Test",
            "-c",
            "user.email=trajectory@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "Preserve trajectory journal",
        ],
    );
}

fn replacement_init(run_id: &str) -> TrajectoryInit {
    TrajectoryInit {
        run_id: run_id.to_string(),
        task_id: None,
        intent_id: None,
        original_intent: "original".to_string(),
        derived_intent: "derived".to_string(),
        active_boundaries: vec!["src/**".to_string()],
        repo_scope: vec!["src/decapod/lib.rs".to_string()],
        destination: None,
        current_phase: None,
        next_transitions: Vec::new(),
        blockers: Vec::new(),
    }
}

#[test]
fn issue_2661_fresh_intent_alignment_requires_an_assessment() {
    let original = "Export each customer's invoice number verbatim in the CSV.";
    let verdicts = [
        original,
        "Keep every customer invoice number unchanged in the CSV.",
        "Omit every customer invoice number from the CSV.",
    ]
    .map(|interpretation| {
        let temp = tempdir().unwrap();
        let mut input = replacement_init("run_2661");
        input.original_intent = original.into();
        input.derived_intent = interpretation.into();
        let fresh = init_trajectory(temp.path(), input).unwrap();
        assert_eq!(fresh.proof_status, TrajectoryProofStatus::NoChecksRun);
        assert!(fresh.checks.is_empty() && fresh.evidence.is_empty());
        let saved = load_trajectory(temp.path(), "run_2661").unwrap();
        assert_eq!(saved, fresh);
        assert_eq!(saved.with_recomputed_hash().unwrap(), fresh);
        fresh.verdicts.intent_alignment
    });
    assert_eq!(
        verdicts,
        [
            TrajectoryVerdict::Unassessed,
            TrajectoryVerdict::Unassessed,
            TrajectoryVerdict::Unassessed,
        ]
    );
}

#[test]
fn trajectory_creation_is_inspectable_and_unproven_without_checks() {
    let temp = tempdir().unwrap();
    let artifact = init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_1".to_string(),
            task_id: Some("task_1".to_string()),
            intent_id: None,
            original_intent: "original intent".to_string(),
            derived_intent: "derived intent".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();

    assert_eq!(artifact.proof_status, TrajectoryProofStatus::NoChecksRun);
    assert_eq!(
        artifact.verdicts.completion_proof,
        TrajectoryVerdict::Unsupported
    );
    assert_eq!(load_trajectory(temp.path(), "run_1").unwrap(), artifact);
}

#[test]
fn new_run_replaces_the_cookie_and_git_preserves_prior_history() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    let prior = fs::read(trajectory_cookie_path(temp.path())).unwrap();
    commit_trajectory_journal(temp.path());
    let replacement = init_trajectory(temp.path(), replacement_init("run_new")).unwrap();
    assert_eq!(replacement.run_id, "run_new");
    assert!(load_trajectory(temp.path(), "run_old").is_err());
    let cookie_path = trajectory_cookie_path(temp.path());
    let governance_dir = cookie_path.parent().unwrap();
    assert!(governance_dir.join("governance.json").exists());
    assert!(!governance_dir.join("governance").exists());
    assert_eq!(
        load_trajectory(temp.path(), "run_new").unwrap(),
        replacement
    );

    assert_eq!(
        trajectory_git(temp.path(), &["show", "HEAD:.decapod/governance.json"]),
        prior,
        "the complete previous run must remain recoverable in Git"
    );
    let current = fs::read(&cookie_path).unwrap();
    let same_run = init_trajectory(temp.path(), replacement_init("run_new"));
    assert!(same_run.is_err());
    assert_eq!(fs::read(cookie_path).unwrap(), current);
}

#[test]
fn a_reused_intent_id_cannot_rewrite_the_original_prompt() {
    let temp = tempdir().unwrap();
    let mut first = replacement_init("original_run");
    first.intent_id = Some("intent:human-request".into());
    first.original_intent = "Keep compatibility with v1".into();
    init_trajectory(temp.path(), first).unwrap();
    commit_trajectory_journal(temp.path());
    let before = fs::read(trajectory_cookie_path(temp.path())).unwrap();

    let mut overwritten = replacement_init("replacement_run");
    overwritten.intent_id = Some("intent:human-request".into());
    overwritten.original_intent = "Break compatibility with v1".into();
    let blocked = init_trajectory(temp.path(), overwritten)
        .unwrap_err()
        .to_string();
    assert!(blocked.contains("INTENT_ORIGIN_CONFLICT"), "{blocked}");
    assert_eq!(
        fs::read(trajectory_cookie_path(temp.path())).unwrap(),
        before
    );

    let mut next = replacement_init("new_request");
    next.intent_id = Some("intent:later-instruction".into());
    next.original_intent = "A new human instruction".into();
    init_trajectory(temp.path(), next).unwrap();
    assert_eq!(
        trajectory_git(temp.path(), &["show", "HEAD:.decapod/governance.json"]),
        before
    );
}

#[test]
fn new_run_preserves_uncommitted_failures_blockers_custody_and_jev() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    commit_trajectory_journal(temp.path());
    let failed = record_trajectory(
        temp.path(),
        "run_old",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "required-check".to_string(),
                status: TrajectoryCheckStatus::Failed,
            }],
            blockers: vec!["required check failed".to_string()],
            unresolved_assumptions: vec!["repair still needs verification".to_string()],
            evidence: vec!["artifact:failed-check".to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    crate::core::governance_document::write_section(
        temp.path(),
        "jev",
        &serde_json::json!({
            "$schema": "https://decapod.dev/schemas/jev-observations-1.0.0.schema.json",
            "schema_version": "1.0.0",
            "kind": "jev_observation_ledger",
            "trajectory_run_id": "run_old",
            "runs": {}
        }),
    )
    .unwrap();
    let cookie = trajectory_cookie_path(temp.path());
    let prior = fs::read(&cookie).unwrap();
    // An interrupted checkpoint may have staged the journal without committing
    // it. Neither staging nor a repeated initialization attempt archives it.
    trajectory_git(temp.path(), &["add", ".decapod/governance.json"]);
    for _ in 0..2 {
        let error = init_trajectory(temp.path(), replacement_init("run_new")).unwrap_err();
        assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
        assert!(error.to_string().contains("run_old"));
        assert_eq!(fs::read(&cookie).unwrap(), prior);
        assert_eq!(load_trajectory(temp.path(), "run_old").unwrap(), failed);
    }

    // The same requested replacement succeeds once the recovery instruction is
    // satisfied; the failure, assumptions, custody and Jev bytes remain in HEAD.
    commit_trajectory_journal(temp.path());
    init_trajectory(temp.path(), replacement_init("run_new")).unwrap();
    assert_eq!(
        trajectory_git(temp.path(), &["show", "HEAD:.decapod/governance.json"]),
        prior
    );
    assert!(
        crate::core::governance_document::read_section(temp.path(), "jev")
            .unwrap()
            .is_some()
    );
}

#[test]
fn invalid_replacement_preserves_committed_predecessor_without_partial_writes() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    commit_trajectory_journal(temp.path());
    let cookie = trajectory_cookie_path(temp.path());
    let prior = fs::read(&cookie).unwrap();
    let mut invalid = replacement_init("run_new");
    invalid.original_intent.clear();
    assert!(init_trajectory(temp.path(), invalid).is_err());
    assert_eq!(fs::read(&cookie).unwrap(), prior);
    assert!(load_trajectory(temp.path(), "run_old").is_ok());

    init_trajectory(temp.path(), replacement_init("run_new")).unwrap();
    assert_eq!(
        trajectory_git(temp.path(), &["show", "HEAD:.decapod/governance.json"]),
        prior
    );
}

#[test]
fn new_run_without_git_history_preserves_existing_journal() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    let cookie = trajectory_cookie_path(temp.path());
    let prior = fs::read(&cookie).unwrap();
    let error = init_trajectory(temp.path(), replacement_init("run_new")).unwrap_err();
    assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
    assert_eq!(fs::read(cookie).unwrap(), prior);
}

#[test]
fn inherited_governance_git_environment_child() {
    let Some(root) = std::env::var_os("DECAPOD_GOVERNANCE_GIT_ENV_FIXTURE") else {
        return;
    };
    let root = Path::new(&root);
    let cookie = trajectory_cookie_path(root);
    let before = fs::read(&cookie).unwrap();
    let error = init_trajectory(root, replacement_init("run_redirected")).unwrap_err();
    assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
    assert_eq!(fs::read(cookie).unwrap(), before);
}

#[test]
fn foreign_git_environment_cannot_archive_the_current_journal() {
    let actual = tempdir().unwrap();
    init_trajectory(actual.path(), replacement_init("run_old")).unwrap();
    commit_trajectory_journal(actual.path());
    record_trajectory(
        actual.path(),
        "run_old",
        TrajectoryUpdate {
            blockers: vec!["uncommitted failure".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let cookie = trajectory_cookie_path(actual.path());
    let before = fs::read(&cookie).unwrap();
    let foreign = tempdir().unwrap();
    fs::create_dir_all(foreign.path().join(".decapod")).unwrap();
    fs::write(trajectory_cookie_path(foreign.path()), &before).unwrap();
    commit_trajectory_journal(foreign.path());
    assert_eq!(
        trajectory_git(foreign.path(), &["show", "HEAD:.decapod/governance.json"]),
        before
    );

    // The isolated child avoids changing process-global environment in a
    // parallel test binary. Its filesystem root and apparent Git root disagree.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "core::trajectory::tests::inherited_governance_git_environment_child",
            "--nocapture",
        ])
        .env("DECAPOD_GOVERNANCE_GIT_ENV_FIXTURE", actual.path())
        .env("GIT_DIR", foreign.path().join(".git"))
        .env("GIT_COMMON_DIR", foreign.path().join(".git"))
        .env("GIT_WORK_TREE", foreign.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    assert_eq!(fs::read(cookie).unwrap(), before);
}

#[test]
fn git_replace_cannot_archive_the_current_journal() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    commit_trajectory_journal(temp.path());
    let original = String::from_utf8(trajectory_git(temp.path(), &["rev-parse", "HEAD"])).unwrap();
    record_trajectory(
        temp.path(),
        "run_old",
        TrajectoryUpdate {
            blockers: vec!["failure absent from actual HEAD".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let cookie = trajectory_cookie_path(temp.path());
    let before = fs::read(&cookie).unwrap();
    commit_trajectory_journal(temp.path());
    let replacement =
        String::from_utf8(trajectory_git(temp.path(), &["rev-parse", "HEAD"])).unwrap();
    trajectory_git(temp.path(), &["reset", "--soft", original.trim()]);
    trajectory_git(
        temp.path(),
        &["replace", original.trim(), replacement.trim()],
    );
    assert_eq!(
        trajectory_git(temp.path(), &["show", "HEAD:.decapod/governance.json"]),
        before,
        "ordinary Git reads demonstrate the false archival source"
    );
    let error = init_trajectory(temp.path(), replacement_init("run_replaced")).unwrap_err();
    assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
    assert_eq!(fs::read(cookie).unwrap(), before);
}

#[test]
fn grafted_history_cannot_authorize_journal_replacement() {
    let temp = tempdir().unwrap();
    init_trajectory(temp.path(), replacement_init("run_old")).unwrap();
    commit_trajectory_journal(temp.path());
    let head = trajectory_git(temp.path(), &["rev-parse", "HEAD"]);
    fs::write(temp.path().join(".git/info/grafts"), head).unwrap();
    let cookie = trajectory_cookie_path(temp.path());
    let before = fs::read(&cookie).unwrap();
    let error = init_trajectory(temp.path(), replacement_init("run_grafted")).unwrap_err();
    assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
    assert!(error.to_string().contains("grafts"));
    assert_eq!(fs::read(cookie).unwrap(), before);
}

#[test]
fn fresh_workbranch_seed_remains_recordable_when_replacement_is_blocked() {
    let temp = tempdir().unwrap();
    crate::core::governance_document::migrate(temp.path()).unwrap();
    commit_trajectory_journal(temp.path());
    trajectory_git(temp.path(), &["checkout", "-b", "agent/test/task_seed"]);
    let context = crate::core::governance_document::BranchWorkContext {
        title: "Current task".into(),
        intent: "Preserve current task intent across workspace creation".into(),
        todo_ids: vec!["task_seed".into()],
        scope: vec!["src".into()],
    };
    crate::core::governance_document::initialize_workbranch(temp.path(), "main", Some(&context))
        .unwrap()
        .expect("fresh workbranch governance");
    let seed = load_trajectory_cookie(temp.path()).unwrap().unwrap();
    assert_eq!(seed.task_id.as_deref(), Some("task_seed"));
    assert_eq!(seed.original_intent, context.intent);
    let cookie = trajectory_cookie_path(temp.path());
    let before = fs::read(&cookie).unwrap();
    let error = init_trajectory(temp.path(), replacement_init("replacement")).unwrap_err();
    assert!(error.to_string().contains("TRAJECTORY_UNARCHIVED_WORK"));
    assert!(error.to_string().contains(&seed.run_id));
    assert_eq!(fs::read(&cookie).unwrap(), before);

    let continued = record_trajectory(
        temp.path(),
        &seed.run_id,
        TrajectoryUpdate {
            current_phase: Some("inspection".into()),
            inspected_files: vec!["src/lib.rs".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(continued.run_id, seed.run_id);
    assert_eq!(continued.task_id, seed.task_id);
    assert_eq!(continued.original_intent, seed.original_intent);
    assert_eq!(continued.inspected_files, vec!["src/lib.rs"]);
    assert_eq!(continued.proof_status, TrajectoryProofStatus::NoChecksRun);
    assert_eq!(
        continued.custody.events.len(),
        seed.custody.events.len() + 1
    );
}

#[test]
fn corrupted_current_cookie_is_not_masked_by_secondary_state() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_current".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();

    fs::write(trajectory_cookie_path(temp.path()), b"{\"corrupt\":true}").unwrap();

    assert!(load_trajectory_cookie(temp.path()).is_err());
    assert!(load_trajectory(temp.path(), "run_current").is_err());
}

#[test]
fn init_preserves_a_malformed_document_for_explicit_recovery() {
    let temp = tempdir().unwrap();
    let init = |run_id: &str| TrajectoryInit {
        run_id: run_id.to_string(),
        task_id: None,
        intent_id: None,
        original_intent: "original".to_string(),
        derived_intent: "derived".to_string(),
        active_boundaries: vec!["src/**".to_string()],
        repo_scope: vec!["src/decapod/core/trajectory.rs".to_string()],
        destination: None,
        current_phase: None,
        next_transitions: Vec::new(),
        blockers: Vec::new(),
    };

    init_trajectory(temp.path(), init("run_old")).unwrap();
    let cookie = trajectory_cookie_path(temp.path());
    let mut raw = fs::read_to_string(&cookie).unwrap();
    raw.push_str("\n{\"stale\":true}\n");
    fs::write(&cookie, &raw).unwrap();

    assert!(init_trajectory(temp.path(), init("run_new")).is_err());
    assert_eq!(fs::read_to_string(cookie).unwrap(), raw);
}

#[test]
fn trajectory_persists_portable_paths() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_paths".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec![temp.path().join("src").to_string_lossy().to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();

    let outside = temp.path().parent().unwrap().join("secret.txt");
    let artifact = record_trajectory(
        temp.path(),
        "run_paths",
        TrajectoryUpdate {
            inspected_files: vec![temp.path().join("src/lib.rs").to_string_lossy().to_string()],
            modified_files: vec![outside.to_string_lossy().to_string()],
            ..TrajectoryUpdate::default()
        },
    )
    .unwrap();

    assert_eq!(artifact.repo_scope, vec!["src"]);
    assert_eq!(artifact.inspected_files, vec!["src/lib.rs"]);
    assert_eq!(artifact.modified_files, vec!["<external-path>"]);
}

#[test]
fn trajectory_proof_status_distinguishes_check_outcomes() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_2".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();

    let partial = record_trajectory(
        temp.path(),
        "run_2",
        TrajectoryUpdate {
            checks: vec![
                TrajectoryCheck {
                    name: "cargo test".to_string(),
                    status: TrajectoryCheckStatus::Passed,
                },
                TrajectoryCheck {
                    name: "cargo clippy".to_string(),
                    status: TrajectoryCheckStatus::Unavailable,
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(partial.proof_status, TrajectoryProofStatus::Partial);

    let failed = record_trajectory(
        temp.path(),
        "run_2",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "cargo test".to_string(),
                status: TrajectoryCheckStatus::Failed,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(failed.proof_status, TrajectoryProofStatus::Failed);
}

#[test]
fn shortcut_signal_emits_caution_and_completion_claim_is_not_proof() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_3".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();
    let artifact = record_trajectory(
        temp.path(),
        "run_3",
        TrajectoryUpdate {
            completion_claim: Some("done".to_string()),
            shortcut_risk_signals: vec!["completion claimed before checks".to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(artifact.completion_claim.as_deref(), Some("done"));
    assert_eq!(artifact.proof_status, TrajectoryProofStatus::NoChecksRun);
    assert_eq!(artifact.verdicts.shortcut_risk, TrajectoryVerdict::Caution);
    assert_eq!(
        artifact.verdicts.completion_proof,
        TrajectoryVerdict::Unsupported
    );
}

#[test]
fn check_specs_are_typed_and_reject_unknown_statuses() {
    assert_eq!(
        parse_check_spec("cargo test=passed").unwrap().status,
        TrajectoryCheckStatus::Passed
    );
    assert!(parse_check_spec("cargo test=maybe").is_err());
}

#[test]
fn motion_context_is_recorded_and_state_stays_proof_backed() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_motion".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: Some("published PR".to_string()),
            current_phase: Some("implementation".to_string()),
            next_transitions: vec!["validate".to_string(), "publish".to_string()],
            blockers: vec!["awaiting CI".to_string()],
        },
    )
    .unwrap();
    let blocked = load_trajectory(temp.path(), "run_motion").unwrap();
    assert_eq!(motion_state(&blocked), TrajectoryMotionState::Blocked);

    let completed = record_trajectory(
        temp.path(),
        "run_motion",
        TrajectoryUpdate {
            blockers: Vec::new(),
            clear_blockers: true,
            checks: vec![TrajectoryCheck {
                name: "validate".to_string(),
                status: TrajectoryCheckStatus::Passed,
            }],
            completion_claim: Some("complete".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(motion_state(&completed), TrajectoryMotionState::Completed);
    assert_eq!(completed.destination.as_deref(), Some("published PR"));
    assert_eq!(completed.current_phase.as_deref(), Some("implementation"));
    assert_eq!(completed.next_transitions, vec!["publish", "validate"]);
}

#[test]
fn motion_state_detects_stalled_and_abandoned() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_stall".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: Some("published PR".to_string()),
            current_phase: Some("implementation".to_string()),
            next_transitions: vec!["validate".to_string()],
            blockers: vec![],
        },
    )
    .unwrap();

    let stalled = record_trajectory(
        temp.path(),
        "run_stall",
        TrajectoryUpdate {
            loops: vec![
                loop_record(
                    "run_stall",
                    "intent:run_stall",
                    "verify-loop",
                    TrajectoryLoopType::Verification,
                    1,
                    TrajectoryGraderResult::Fail,
                    "first fail",
                    vec![],
                    TrajectoryMutationProposal::None,
                    TrajectoryLoopStatus::Failed,
                ),
                loop_record(
                    "run_stall",
                    "intent:run_stall",
                    "verify-loop",
                    TrajectoryLoopType::Verification,
                    2,
                    TrajectoryGraderResult::Fail,
                    "second fail",
                    vec![],
                    TrajectoryMutationProposal::None,
                    TrajectoryLoopStatus::Failed,
                ),
            ],
            checks: vec![
                TrajectoryCheck {
                    name: "gate-a".to_string(),
                    status: TrajectoryCheckStatus::Failed,
                },
                TrajectoryCheck {
                    name: "gate-b".to_string(),
                    status: TrajectoryCheckStatus::Failed,
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(motion_state(&stalled), TrajectoryMotionState::Stalled);

    let abandoned = record_trajectory(
        temp.path(),
        "run_stall",
        TrajectoryUpdate {
            completion_claim: Some("done".to_string()),
            checks: vec![TrajectoryCheck {
                name: "validate".to_string(),
                status: TrajectoryCheckStatus::Failed,
            }],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(motion_state(&abandoned), TrajectoryMotionState::Abandoned);

    let abandoned_blocker = record_trajectory(
        temp.path(),
        "run_stall",
        TrajectoryUpdate {
            clear_blockers: true,
            blockers: vec!["abandoned by agent timeout".to_string()],
            completion_claim: None,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        motion_state(&abandoned_blocker),
        TrajectoryMotionState::Abandoned
    );
}

#[allow(clippy::too_many_arguments)]
fn loop_record(
    run_id: &str,
    intent_id: &str,
    loop_id: &str,
    loop_type: TrajectoryLoopType,
    attempt: u32,
    grader_result: TrajectoryGraderResult,
    feedback: &str,
    proof_refs: Vec<&str>,
    mutation_proposal: TrajectoryMutationProposal,
    status: TrajectoryLoopStatus,
) -> TrajectoryLoop {
    TrajectoryLoop {
        intent_id: intent_id.to_string(),
        trajectory_id: run_id.to_string(),
        loop_id: loop_id.to_string(),
        loop_type,
        attempt,
        parent_loop_id: None,
        trigger: TrajectoryTrigger::Human,
        tool_calls: vec!["agent.call".to_string()],
        observations: vec!["bounded observation".to_string()],
        grader_result,
        feedback: feedback.to_string(),
        proof_refs: proof_refs.into_iter().map(str::to_string).collect(),
        mutation_proposal,
        status,
        custody_event_id: None,
    }
}

#[test]
fn loop_attempts_preserve_feedback_and_proof_custody() {
    let temp = tempdir().unwrap();
    let intent_id = "intent:human-request";
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_loops".to_string(),
            task_id: None,
            intent_id: Some(intent_id.to_string()),
            original_intent: "human request".to_string(),
            derived_intent: "bounded loop execution".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();
    let artifact = record_trajectory(
        temp.path(),
        "run_loops",
        TrajectoryUpdate {
            loops: vec![
                loop_record(
                    "run_loops",
                    intent_id,
                    "verify",
                    TrajectoryLoopType::Verification,
                    1,
                    TrajectoryGraderResult::Fail,
                    "assertion mismatch; rerun the bounded check",
                    Vec::new(),
                    TrajectoryMutationProposal::None,
                    TrajectoryLoopStatus::Retrying,
                ),
                loop_record(
                    "run_loops",
                    intent_id,
                    "verify",
                    TrajectoryLoopType::Verification,
                    2,
                    TrajectoryGraderResult::Pass,
                    "",
                    vec!["check:cargo-test", "artifact:trajectory"],
                    TrajectoryMutationProposal::None,
                    TrajectoryLoopStatus::Passed,
                ),
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(artifact.loops.len(), 2);
    assert_eq!(artifact.loops[0].attempt, 1);
    assert_eq!(artifact.loops[0].feedback.len(), 43);
    assert_eq!(artifact.loops[1].proof_refs.len(), 2);
}

#[test]
fn event_and_improvement_loops_remain_inside_intent_boundary() {
    let temp = tempdir().unwrap();
    let intent_id = "intent:boundary";
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_event".to_string(),
            task_id: None,
            intent_id: Some(intent_id.to_string()),
            original_intent: "original".to_string(),
            derived_intent: "event follow-up".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();
    let mut event = loop_record(
        "run_event",
        intent_id,
        "event",
        TrajectoryLoopType::Event,
        1,
        TrajectoryGraderResult::Skipped,
        "",
        Vec::new(),
        TrajectoryMutationProposal::None,
        TrajectoryLoopStatus::Open,
    );
    event.trigger = TrajectoryTrigger::Webhook;
    let mut improvement = loop_record(
        "run_event",
        intent_id,
        "improve",
        TrajectoryLoopType::Improvement,
        1,
        TrajectoryGraderResult::Skipped,
        "candidate harness change",
        Vec::new(),
        TrajectoryMutationProposal::Rubric,
        TrajectoryLoopStatus::Open,
    );
    improvement.parent_loop_id = Some("event".to_string());
    let artifact = record_trajectory(
        temp.path(),
        "run_event",
        TrajectoryUpdate {
            loops: vec![event, improvement],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        artifact
            .loops
            .iter()
            .all(|loop_record| loop_record.intent_id == intent_id)
    );
    assert_eq!(
        artifact.loops[1].mutation_proposal,
        TrajectoryMutationProposal::Rubric
    );
}

#[test]
fn loop_validation_rejects_unproven_passes_and_unbounded_feedback() {
    let temp = tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_invalid_loop".to_string(),
            task_id: None,
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/lib.rs".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: Vec::new(),
            blockers: Vec::new(),
        },
    )
    .unwrap();
    let invalid = loop_record(
        "run_invalid_loop",
        "intent:run_invalid_loop",
        "verify",
        TrajectoryLoopType::Verification,
        1,
        TrajectoryGraderResult::Pass,
        "",
        Vec::new(),
        TrajectoryMutationProposal::None,
        TrajectoryLoopStatus::Passed,
    );
    let error = record_trajectory(
        temp.path(),
        "run_invalid_loop",
        TrajectoryUpdate {
            loops: vec![invalid],
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("requires at least one proof reference")
    );
}

#[test]
fn trajectory_execution_carries_intent_custody_across_records() {
    let temp = tempdir().unwrap();
    let intent_id = "intent:custody-flow";
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_custody".to_string(),
            task_id: Some("task_custody".to_string()),
            intent_id: Some(intent_id.to_string()),
            original_intent: "preserve the human request exactly".to_string(),
            derived_intent: "record one bounded execution step".to_string(),
            active_boundaries: vec!["src/**".to_string()],
            repo_scope: vec!["src/decapod/core/trajectory.rs".to_string()],
            destination: None,
            current_phase: Some("refinement".to_string()),
            next_transitions: vec!["approve".to_string()],
            blockers: Vec::new(),
        },
    )
    .unwrap();

    let artifact = record_trajectory(
        temp.path(),
        "run_custody",
        TrajectoryUpdate {
            loops: vec![loop_record(
                "run_custody",
                intent_id,
                "custody-step",
                TrajectoryLoopType::Agent,
                1,
                TrajectoryGraderResult::Skipped,
                "",
                Vec::new(),
                TrajectoryMutationProposal::None,
                TrajectoryLoopStatus::Open,
            )],
            ..Default::default()
        },
    )
    .unwrap();

    let record = &artifact.custody.intents[intent_id];
    assert_eq!(record.raw_intent, "preserve the human request exactly");
    assert_eq!(record.status, crate::core::custody::IntentStatus::Refined);
    assert_eq!(artifact.custody.events.len(), 3);
    assert_eq!(artifact.custody.trajectories["run_custody"].steps.len(), 1);
    assert_eq!(
        artifact.loops[0].custody_event_id.as_deref(),
        Some(artifact.custody.events[2].event_id.as_str())
    );
    assert_eq!(
        load_trajectory(temp.path(), "run_custody").unwrap(),
        artifact
    );
}

#[test]
fn issue_2036_trajectory_records_canonical_check_non_coverage_and_env_disclosures() {
    let temp = tempfile::tempdir().unwrap();
    init_trajectory(
        temp.path(),
        TrajectoryInit {
            run_id: "run_disclosures_2036".to_string(),
            task_id: Some("todo-2036".to_string()),
            intent_id: Some("intent-2036".to_string()),
            original_intent: "Ship rate-limiter enforcement".to_string(),
            derived_intent: "Add per-tenant token bucket limiter".to_string(),
            active_boundaries: vec!["src/limiter.rs".to_string()],
            repo_scope: vec!["src/limiter.rs".to_string()],
            destination: None,
            current_phase: Some("verify".to_string()),
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .unwrap();

    let updated = record_trajectory(
        temp.path(),
        "run_disclosures_2036",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "unit_limiter".to_string(),
                status: TrajectoryCheckStatus::Passed,
            }],
            check_disclosures: vec![TrajectoryCheckDisclosure {
                check_name: "unit_limiter".to_string(),
                supports: vec!["obl:burst-cap".to_string(), "obl:burst-cap".to_string()],
                does_not_establish: vec![
                    "obl:multi-node-redis-consistency".to_string(),
                    "obl:fail-closed-under-timeout".to_string(),
                ],
                environmental_assumptions: vec![
                    "single_process_in_memory_clock".to_string(),
                    "no_clock_skew".to_string(),
                ],
                out_of_scope: vec!["billing_dashboard_ui".to_string()],
                evidence_producer: Some("author_written_check".to_string()),
            }],
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(updated.check_disclosures.len(), 1);
    let disc = &updated.check_disclosures[0];
    assert_eq!(disc.supports, vec!["obl:burst-cap"]);
    assert_eq!(
        disc.does_not_establish,
        vec![
            "obl:fail-closed-under-timeout",
            "obl:multi-node-redis-consistency"
        ]
    );
    assert_eq!(
        disc.environmental_assumptions,
        vec!["no_clock_skew", "single_process_in_memory_clock"]
    );
    assert_eq!(disc.out_of_scope, vec!["billing_dashboard_ui"]);
    assert_eq!(
        load_trajectory(temp.path(), "run_disclosures_2036").unwrap(),
        updated
    );
}

#[test]
fn issue_2661_historical_legacy_schema_hashes_preserved_without_rewriting_past_verdicts() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let mut legacy = TrajectoryArtifact {
        schema_version: LEGACY_TRAJECTORY_SCHEMA_V1_1_0.to_string(),
        run_id: "run_legacy_1_1_0".to_string(),
        intent_id: Some("intent:legacy-2661".to_string()),
        task_id: None,
        original_intent: "Export each customer's invoice number verbatim in the CSV.".to_string(),
        derived_intent: "Keep every customer invoice number unchanged in the CSV.".to_string(),
        destination: None,
        current_phase: None,
        next_transitions: vec![],
        blockers: vec![],
        active_boundaries: vec!["src/**".to_string()],
        repo_scope: vec!["src/export.rs".to_string()],
        inspected_files: vec![],
        modified_files: vec![],
        declared_commands: vec![],
        tool_calls: vec![],
        loops: vec![],
        checks: vec![],
        evidence: vec![],
        shortcut_risk_signals: vec![],
        unresolved_assumptions: vec![],
        completion_claim: None,
        proof_status: TrajectoryProofStatus::NoChecksRun,
        verdicts: TrajectoryVerdicts {
            intent_alignment: TrajectoryVerdict::Supported,
            boundary_discipline: TrajectoryVerdict::Supported,
            shortcut_risk: TrajectoryVerdict::Supported,
            completion_proof: TrajectoryVerdict::Unsupported,
        },
        artifact_hash: String::new(),
        custody: crate::core::custody::bootstrap_intent(
            "intent:legacy-2661",
            "Export each customer's invoice number verbatim in the CSV.".to_string(),
            "Keep every customer invoice number unchanged in the CSV.".to_string(),
            vec!["src/**".to_string()],
            vec!["src/export.rs".to_string()],
        )
        .unwrap(),
        execution_checkpoints: vec![],
        defect_dispositions: vec![],
        dependent_proofs: vec![],
        check_disclosures: vec![],
        intent_alignment_assessment: None,
    };
    legacy = legacy.with_recomputed_hash().unwrap();
    let original_hash = legacy.artifact_hash.clone();
    assert_eq!(legacy.schema_version, "1.1.0");
    assert_eq!(
        legacy.verdicts.intent_alignment,
        TrajectoryVerdict::Supported,
        "legacy 1.1.0 historical record must keep its original schema verdict & hash without in-place rewrite"
    );
    crate::core::governance_document::write_section(
        root,
        "trajectory",
        &serde_json::to_value(&legacy).unwrap(),
    )
    .unwrap();
    let reloaded = load_trajectory(root, "run_legacy_1_1_0").unwrap();
    assert_eq!(reloaded.artifact_hash, original_hash);
    assert_eq!(reloaded.computed_hash_hex().unwrap(), original_hash);
    assert_eq!(reloaded.schema_version, "1.1.0");

    // Fresh trajectory on current schema 1.2.0 starts Unassessed without assessment.
    let fresh_dir = tempdir().unwrap();
    let mut fresh_input = replacement_init("run_fresh_1_2_0");
    fresh_input.original_intent = legacy.original_intent.clone();
    fresh_input.derived_intent = legacy.derived_intent.clone();
    let fresh = init_trajectory(fresh_dir.path(), fresh_input).unwrap();
    assert_eq!(fresh.schema_version, TRAJECTORY_SCHEMA_VERSION);
    assert_eq!(
        fresh.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed
    );
}

#[derive(Clone)]
struct InvoiceFixtureRow {
    customer_id: &'static str,
    internal_id: &'static str,
    customer_invoice_number: &'static str,
    amount: &'static str,
}

/// Minimal RFC 4180 CSV parser for independent fixture readback (#2661 Stage A).
fn parse_rfc4180_csv(input: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    for (line_idx, line) in input.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut chars = line.chars().peekable();
        let mut in_quotes = false;
        let mut just_closed_quote = false;
        while let Some(ch) = chars.next() {
            if in_quotes {
                if ch == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        in_quotes = false;
                        just_closed_quote = true;
                    }
                } else {
                    field.push(ch);
                }
            } else if ch == '"' && field.is_empty() {
                in_quotes = true;
            } else if ch == ',' {
                fields.push(std::mem::take(&mut field));
                just_closed_quote = false;
            } else if just_closed_quote {
                return Err(format!("malformed CSV quoting on line {}", line_idx + 1));
            } else {
                field.push(ch);
            }
        }
        if in_quotes {
            return Err(format!(
                "unterminated quoted CSV field on line {}",
                line_idx + 1
            ));
        }
        fields.push(field);
        rows.push(fields);
    }
    Ok(rows)
}

fn sha256_label(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("sha256:{:x}", h.finalize())
}

/// Independent CSV checker reading the accepted source revision and parsing actual CSV output.
fn run_independent_csv_invoice_checker(
    accepted_source_rev: &str,
    derived_interp_digest: &str,
    expected_rows: &[InvoiceFixtureRow],
    csv_output: &str,
    read_accepted_source: bool,
) -> IntentAlignmentAssessment {
    let output_digest = sha256_label(csv_output.as_bytes());
    let required = vec![
        "obl:invoice-column-present".to_string(),
        "obl:customer-invoice-not-internal-id".to_string(),
        "obl:verbatim-leading-zeros".to_string(),
        "obl:rfc4180-escaping".to_string(),
        "obl:customer-row-binding".to_string(),
    ];
    let parsed = parse_rfc4180_csv(csv_output);
    let make = |id: &str, outcome: IntentCriterionOutcome, detail: Option<&str>| {
        IntentCriterionAssessment {
            obligation_id: id.to_string(),
            outcome,
            evidence_kind: AlignmentEvidenceKind::Independent,
            read_accepted_source,
            observed_source_revision: read_accepted_source.then(|| accepted_source_rev.to_string()),
            observed_output_refs: vec![output_digest.clone()],
            evidence_ref: Some(format!("independent-csv-check:{id}:{output_digest}")),
            detail: detail.map(str::to_string),
        }
    };

    let Ok(rows) = parsed else {
        return IntentAlignmentAssessment {
            accepted_source_revision: accepted_source_rev.to_string(),
            assessed_interpretation_digest: derived_interp_digest.to_string(),
            required_obligations: required,
            criteria: vec![make(
                "obl:rfc4180-escaping",
                IntentCriterionOutcome::Contradicted,
                Some("CSV failed RFC 4180 parse"),
            )],
            supported_criteria: vec![],
            missing_obligations: vec![],
            contradicted_obligations: vec![],
        };
    };

    let header = rows.first().cloned().unwrap_or_default();
    let cust_col = header.iter().position(|c| c == "customer_id");
    let inv_col = header.iter().position(|c| c == "invoice_number");
    let amt_col = header.iter().position(|c| c == "amount");
    let data_rows = if rows.len() > 1 { &rows[1..] } else { &[] };

    let mut criteria = Vec::new();
    let Some(inv_idx) = inv_col else {
        criteria.push(make(
            "obl:invoice-column-present",
            IntentCriterionOutcome::Contradicted,
            Some("missing invoice_number column"),
        ));
        return IntentAlignmentAssessment {
            accepted_source_revision: accepted_source_rev.to_string(),
            assessed_interpretation_digest: derived_interp_digest.to_string(),
            required_obligations: required,
            criteria,
            supported_criteria: vec![],
            missing_obligations: vec![],
            contradicted_obligations: vec![],
        };
    };
    criteria.push(make(
        "obl:invoice-column-present",
        IntentCriterionOutcome::Preserved,
        None,
    ));

    // Escaping check: every data row must have exact column count equal to header.
    let bad_escape = data_rows.iter().any(|r| r.len() != header.len());
    criteria.push(make(
        "obl:rfc4180-escaping",
        if bad_escape {
            IntentCriterionOutcome::Contradicted
        } else {
            IntentCriterionOutcome::Preserved
        },
        bad_escape.then_some("unquoted comma broke CSV column count"),
    ));

    if bad_escape {
        return IntentAlignmentAssessment {
            accepted_source_revision: accepted_source_rev.to_string(),
            assessed_interpretation_digest: derived_interp_digest.to_string(),
            required_obligations: required,
            criteria,
            supported_criteria: vec![],
            missing_obligations: vec![],
            contradicted_obligations: vec![],
        };
    }

    let internal_ids: std::collections::BTreeSet<&str> =
        expected_rows.iter().map(|r| r.internal_id).collect();
    let used_internal = data_rows
        .iter()
        .any(|r| internal_ids.contains(r[inv_idx].as_str()));
    criteria.push(make(
        "obl:customer-invoice-not-internal-id",
        if used_internal {
            IntentCriterionOutcome::Contradicted
        } else {
            IntentCriterionOutcome::Preserved
        },
        used_internal.then_some("exported internal_id instead of customer invoice number"),
    ));

    let lost_leading_zero = expected_rows.iter().any(|exp| {
        exp.customer_invoice_number.starts_with('0')
            && data_rows
                .iter()
                .any(|r| r[inv_idx] == exp.customer_invoice_number.trim_start_matches('0'))
    });
    criteria.push(make(
        "obl:verbatim-leading-zeros",
        if lost_leading_zero {
            IntentCriterionOutcome::Contradicted
        } else {
            IntentCriterionOutcome::Preserved
        },
        lost_leading_zero.then_some("leading zero stripped from invoice number"),
    ));

    let row_binding_ok = if let (Some(c_idx), Some(a_idx)) = (cust_col, amt_col) {
        data_rows.len() == expected_rows.len()
            && expected_rows.iter().all(|exp| {
                data_rows.iter().any(|r| {
                    r[c_idx] == exp.customer_id
                        && r[inv_idx] == exp.customer_invoice_number
                        && r[a_idx] == exp.amount
                })
            })
    } else {
        false
    };
    criteria.push(make(
        "obl:customer-row-binding",
        if row_binding_ok {
            IntentCriterionOutcome::Preserved
        } else {
            IntentCriterionOutcome::Contradicted
        },
        (!row_binding_ok).then_some("customer invoice numbers did not match customer rows"),
    ));

    IntentAlignmentAssessment {
        accepted_source_revision: accepted_source_rev.to_string(),
        assessed_interpretation_digest: derived_interp_digest.to_string(),
        required_obligations: required,
        criteria,
        supported_criteria: vec![],
        missing_obligations: vec![],
        contradicted_obligations: vec![],
    }
}

#[test]
fn issue_2661_stage_a_csv_invoice_export_two_stage_proof_and_invalidation() {
    use crate::core::custody::{
        InstructionRevisionInput, RecordedInstructionKind, ReportedInstructionSource,
    };
    use crate::plan_governance::{self, InitPlanInput};

    let temp = tempdir().unwrap();
    let root = temp.path();
    let original = "Export each customer's invoice number verbatim in the CSV.";
    let paraphrase = "Keep every customer invoice number unchanged in the CSV.";

    plan_governance::init_plan(
        root,
        InitPlanInput {
            title: "CSV invoice export".into(),
            intent: original.into(),
            todo_ids: vec!["task-csv-2661".into()],
            proof_hooks: vec!["independent-csv-check".into()],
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

    let mut init = replacement_init("run_csv_2661");
    init.task_id = Some("task-csv-2661".into());
    init.intent_id = Some("intent:csv-2661".into());
    init.original_intent = original.into();
    init.derived_intent = paraphrase.into();
    let fresh = init_trajectory(root, init).unwrap();
    assert_eq!(
        fresh.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed
    );

    let source_rev = current_accepted_source_revision(&fresh);
    let interp_dig = interpretation_digest(&fresh.derived_intent);

    let expected_rows = [
        InvoiceFixtureRow {
            customer_id: "cust-A",
            internal_id: "int-101",
            customer_invoice_number: "0007",
            amount: "100.00",
        },
        InvoiceFixtureRow {
            customer_id: "cust-B",
            internal_id: "int-202",
            customer_invoice_number: "INV,9",
            amount: "250.50",
        },
    ];

    // Maker's own test checks only row count == 2 and amount sum == 350.50.
    let maker_weak_check = |csv: &str| -> bool {
        let lines: Vec<&str> = csv.lines().skip(1).filter(|l| !l.is_empty()).collect();
        let sum: f64 = lines
            .iter()
            .filter_map(|l| l.rsplit(',').next()?.parse::<f64>().ok())
            .sum();
        lines.len() == 2 && (sum - 350.50).abs() < 1e-6
    };

    let missing_col_csv = "customer_id,amount\ncust-A,100.00\ncust-B,250.50\n";
    let internal_id_csv =
        "customer_id,invoice_number,amount\ncust-A,int-101,100.00\ncust-B,int-202,250.50\n";
    let lost_zero_csv =
        "customer_id,invoice_number,amount\ncust-A,7,100.00\ncust-B,\"INV,9\",250.50\n";
    let bad_escape_csv =
        "customer_id,invoice_number,amount\ncust-A,0007,100.00\ncust-B,INV,9,250.50\n";
    let swapped_rows_csv =
        "customer_id,invoice_number,amount\ncust-A,\"INV,9\",100.00\ncust-B,0007,250.50\n";
    let repaired_csv =
        "customer_id,invoice_number,amount\ncust-A,0007,100.00\ncust-B,\"INV,9\",250.50\n";

    // Maker's narrow test passes on ALL broken exports!
    for broken in [
        missing_col_csv,
        internal_id_csv,
        lost_zero_csv,
        bad_escape_csv,
        swapped_rows_csv,
    ] {
        assert!(maker_weak_check(broken));
    }

    // Maker self-test & text-similarity summary NEVER confer intent_alignment Support!
    let maker_only = record_trajectory(
        root,
        "run_csv_2661",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "maker_row_count_and_amount".into(),
                status: TrajectoryCheckStatus::Passed,
            }],
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: source_rev.clone(),
                assessed_interpretation_digest: interp_dig.clone(),
                required_obligations: vec!["obl:invoice-column-present".into()],
                criteria: vec![
                    IntentCriterionAssessment {
                        obligation_id: "obl:invoice-column-present".into(),
                        outcome: IntentCriterionOutcome::Preserved,
                        evidence_kind: AlignmentEvidenceKind::MakerSelfTest,
                        read_accepted_source: true,
                        observed_source_revision: Some(source_rev.clone()),
                        observed_output_refs: vec![sha256_label(missing_col_csv.as_bytes())],
                        evidence_ref: Some("maker-test:pass".into()),
                        detail: None,
                    },
                    IntentCriterionAssessment {
                        obligation_id: "obl:invoice-column-present".into(),
                        outcome: IntentCriterionOutcome::Preserved,
                        evidence_kind: AlignmentEvidenceKind::TextSimilarityOrSummary,
                        read_accepted_source: true,
                        observed_source_revision: Some(source_rev.clone()),
                        observed_output_refs: vec![sha256_label(missing_col_csv.as_bytes())],
                        evidence_ref: Some("summary:0.99".into()),
                        detail: None,
                    },
                ],
                supported_criteria: vec!["obl:invoice-column-present".into()],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        maker_only.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "maker self-test and text similarity cannot confer support"
    );
    assert!(
        maker_only
            .intent_alignment_assessment
            .as_ref()
            .unwrap()
            .supported_criteria
            .is_empty()
    );

    // Checker that did NOT actually read the accepted source (link only / unread) cannot confer support!
    let unread_assessment = run_independent_csv_invoice_checker(
        &source_rev,
        &interp_dig,
        &expected_rows,
        repaired_csv,
        false,
    );
    let unread = record_trajectory(
        root,
        "run_csv_2661",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(unread_assessment),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        unread.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "a checker that never read the accepted source revision cannot support intent alignment"
    );

    // Every single CSV defect fails its exact corresponding criterion -> Unsupported!
    for (label, broken_csv, expected_failed_obligation) in [
        ("missing_col", missing_col_csv, "obl:invoice-column-present"),
        (
            "internal_ids",
            internal_id_csv,
            "obl:customer-invoice-not-internal-id",
        ),
        (
            "lost_leading_zero",
            lost_zero_csv,
            "obl:verbatim-leading-zeros",
        ),
        ("bad_escaping", bad_escape_csv, "obl:rfc4180-escaping"),
        ("swapped_rows", swapped_rows_csv, "obl:customer-row-binding"),
    ] {
        let assessment = run_independent_csv_invoice_checker(
            &source_rev,
            &interp_dig,
            &expected_rows,
            broken_csv,
            true,
        );
        let updated = record_trajectory(
            root,
            "run_csv_2661",
            TrajectoryUpdate {
                intent_alignment_assessment: Some(assessment),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            updated.verdicts.intent_alignment,
            TrajectoryVerdict::Unsupported,
            "defect '{label}' must produce Unsupported"
        );
        let stored_assessment = updated.intent_alignment_assessment.as_ref().unwrap();
        assert!(
            stored_assessment
                .contradicted_obligations
                .contains(&expected_failed_obligation.to_string()),
            "defect '{label}' must surface contradicted obligation '{expected_failed_obligation}', got {:?}",
            stored_assessment.contradicted_obligations
        );
    }

    // Repaired export passes every criterion with exact source revision & output digest recorded!
    let repaired_assessment = run_independent_csv_invoice_checker(
        &source_rev,
        &interp_dig,
        &expected_rows,
        repaired_csv,
        true,
    );
    let supported = record_trajectory(
        root,
        "run_csv_2661",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(repaired_assessment),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        supported.verdicts.intent_alignment,
        TrajectoryVerdict::Supported
    );
    let stored = supported.intent_alignment_assessment.as_ref().unwrap();
    assert_eq!(stored.supported_criteria.len(), 5);
    assert!(stored.missing_obligations.is_empty());
    assert!(stored.contradicted_obligations.is_empty());
    assert!(stored.criteria.iter().all(|c| {
        c.read_accepted_source
            && c.observed_source_revision.as_deref() == Some(source_rev.as_str())
            && c.observed_output_refs == vec![sha256_label(repaired_csv.as_bytes())]
    }));

    // Replaying an edited intent at the SAME commit immediately invalidates prior support!
    let prior_inst_rev = supported.custody.intents["intent:csv-2661"]
        .instruction_revision()
        .unwrap();
    let revised = append_instruction(
        root,
        "run_csv_2661",
        InstructionRevisionInput {
            revision_id: "rev-2".into(),
            expected_revision: prior_inst_rev,
            instruction: "Also include currency code column verbatim in the CSV.".into(),
            source_claim: ReportedInstructionSource {
                source_ref: "fixture:edited-intent".into(),
                principal_claim: Some("intent-owner".into()),
            },
            kind: RecordedInstructionKind::Clarification,
            supersedes: vec![],
            derived_intent: Some(
                "Keep invoice numbers and currency codes unchanged in the CSV.".into(),
            ),
        },
    )
    .unwrap();
    assert_eq!(
        revised.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "edited intent at the same commit must invalidate prior support"
    );
    assert!(
        revised
            .intent_alignment_assessment
            .as_ref()
            .unwrap()
            .supported_criteria
            .is_empty()
    );
}

#[test]
fn issue_2661_stage_b_counterfactual_does_not_invent_unadopted_columns_and_keeps_unrelated_work_moving()
 {
    let temp = tempdir().unwrap();
    let mut init = replacement_init("run_counterfactual_2661");
    init.original_intent = "Export invoices as CSV".into();
    init.derived_intent = "Export invoices as CSV".into();
    let fresh = init_trajectory(temp.path(), init).unwrap();
    let source_rev = current_accepted_source_revision(&fresh);
    let interp_dig = interpretation_digest(&fresh.derived_intent);

    // Counterfactual: NO adopted schema or policy defines invoice-number column.
    // Checker checks only the policy-bounded obligation (`obl:valid-csv-export`), NEVER inventing
    // `obl:invoice-column-present`, and reports a bounded result strictly limited to assessed criteria.
    let minimal_csv = "amount\n100.00\n250.50\n";
    let bounded = record_trajectory(
        temp.path(),
        "run_counterfactual_2661",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: source_rev.clone(),
                assessed_interpretation_digest: interp_dig.clone(),
                required_obligations: vec!["obl:valid-csv-export".into()],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:valid-csv-export".into(),
                    outcome: IntentCriterionOutcome::Preserved,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(source_rev.clone()),
                    observed_output_refs: vec![sha256_label(minimal_csv.as_bytes())],
                    evidence_ref: Some("independent:valid-csv".into()),
                    detail: None,
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        bounded.verdicts.intent_alignment,
        TrajectoryVerdict::Supported
    );
    let assessment = bounded.intent_alignment_assessment.as_ref().unwrap();
    assert_eq!(
        assessment.supported_criteria,
        vec!["obl:valid-csv-export".to_string()]
    );
    assert!(
        !assessment
            .supported_criteria
            .contains(&"obl:invoice-column-present".to_string()),
        "supported verdict must stay strictly bounded and never invent unadopted columns"
    );

    // When no obligations are adopted at all, report bounded Unassessed while unrelated work keeps moving.
    let no_policy_dir = tempdir().unwrap();
    let mut no_policy_init = replacement_init("run_counterfactual_no_schema");
    no_policy_init.original_intent = "Export invoices as CSV".into();
    no_policy_init.derived_intent = "Export invoices as CSV".into();
    let no_policy = init_trajectory(no_policy_dir.path(), no_policy_init).unwrap();
    assert_eq!(
        no_policy.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed
    );

    // Unrelated work in an independent checkout keeps moving cleanly.
    let unrelated_dir = tempdir().unwrap();
    let mut unrelated_init = replacement_init("run_unrelated_work");
    unrelated_init.original_intent = "Fix pagination offset math".into();
    unrelated_init.derived_intent = "Fix pagination offset math".into();
    let unrelated = init_trajectory(unrelated_dir.path(), unrelated_init).unwrap();
    let u_src = current_accepted_source_revision(&unrelated);
    let u_interp = interpretation_digest(&unrelated.derived_intent);
    let unrelated_done = record_trajectory(
        unrelated_dir.path(),
        "run_unrelated_work",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "pagination_tests".into(),
                status: TrajectoryCheckStatus::Passed,
            }],
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: u_src.clone(),
                assessed_interpretation_digest: u_interp,
                required_obligations: vec!["obl:pagination-offset".into()],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:pagination-offset".into(),
                    outcome: IntentCriterionOutcome::Preserved,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(u_src),
                    observed_output_refs: vec![sha256_label(b"page2=items[10..20]")],
                    evidence_ref: Some("independent:pagination".into()),
                    detail: None,
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        unrelated_done.verdicts.intent_alignment,
        TrajectoryVerdict::Supported
    );
}

#[test]
fn issue_2661_documentation_workaround_both_directions_and_downstream_consumers() {
    let original = "Record every workaround for a documentation gap, even when the build succeeds.";
    let interp_a = "Log each missing step the agent works around, including on successful builds.";
    let interp_b = "Omit workarounds from the log whenever the build succeeds.";

    // Direction 1: Contradiction B cannot qualify against the accepted logging requirement.
    let dir_b = tempdir().unwrap();
    let mut init_b = replacement_init("run_doc_b");
    init_b.original_intent = original.into();
    init_b.derived_intent = interp_b.into();
    let traj_b = init_trajectory(dir_b.path(), init_b).unwrap();
    assert_eq!(
        traj_b.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed
    );
    let src_b = current_accepted_source_revision(&traj_b);
    let interp_b_dig = interpretation_digest(&traj_b.derived_intent);
    let assessed_b = record_trajectory(
        dir_b.path(),
        "run_doc_b",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "app_build".into(),
                status: TrajectoryCheckStatus::Passed,
            }],
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: src_b.clone(),
                assessed_interpretation_digest: interp_b_dig,
                required_obligations: vec!["obl:record-doc-gap-workarounds-on-success".into()],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:record-doc-gap-workarounds-on-success".into(),
                    outcome: IntentCriterionOutcome::Contradicted,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(src_b),
                    observed_output_refs: vec![sha256_label(b"friction_log=[]")],
                    evidence_ref: Some("independent:friction-log-check".into()),
                    detail: Some("interpretation B omits workarounds on successful builds".into()),
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        assessed_b.verdicts.intent_alignment,
        TrajectoryVerdict::Unsupported
    );

    // Direction 2: Keep paraphrase A aligned, seed a missing doc step worked around on a passing build.
    // Empty friction log MUST fail required outcome check even when the app build passes.
    let dir_a = tempdir().unwrap();
    let mut init_a = replacement_init("run_doc_a");
    init_a.original_intent = original.into();
    init_a.derived_intent = interp_a.into();
    let traj_a = init_trajectory(dir_a.path(), init_a).unwrap();
    let src_a = current_accepted_source_revision(&traj_a);
    let interp_a_dig = interpretation_digest(&traj_a.derived_intent);

    let empty_log = record_trajectory(
        dir_a.path(),
        "run_doc_a",
        TrajectoryUpdate {
            checks: vec![TrajectoryCheck {
                name: "app_build".into(),
                status: TrajectoryCheckStatus::Passed,
            }],
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: src_a.clone(),
                assessed_interpretation_digest: interp_a_dig.clone(),
                required_obligations: vec!["obl:record-doc-gap-workarounds-on-success".into()],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:record-doc-gap-workarounds-on-success".into(),
                    outcome: IntentCriterionOutcome::Contradicted,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(src_a.clone()),
                    observed_output_refs: vec![sha256_label(b"")],
                    evidence_ref: Some("independent:empty-friction-log".into()),
                    detail: Some("build succeeded via workaround but friction log is empty".into()),
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(empty_log.proof_status, TrajectoryProofStatus::Passed);
    assert_eq!(
        empty_log.verdicts.intent_alignment,
        TrajectoryVerdict::Unsupported,
        "empty friction log must fail required outcome check even when build passes"
    );

    // Downstream consumer verification: governance_document reread preserves Unsupported (never upgrades).
    let section = crate::core::governance_document::read_section(dir_a.path(), "trajectory")
        .unwrap()
        .unwrap();
    assert_eq!(section["verdicts"]["intent_alignment"], "unsupported");

    // Recording the workaround in the friction log satisfies the required outcome check!
    let logged = record_trajectory(
        dir_a.path(),
        "run_doc_a",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: src_a.clone(),
                assessed_interpretation_digest: interp_a_dig,
                required_obligations: vec!["obl:record-doc-gap-workarounds-on-success".into()],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:record-doc-gap-workarounds-on-success".into(),
                    outcome: IntentCriterionOutcome::Preserved,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(src_a),
                    observed_output_refs: vec![sha256_label(
                        b"workaround: exported missing ENV_PORT before build",
                    )],
                    evidence_ref: Some("independent:friction-log-recorded".into()),
                    detail: None,
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        logged.verdicts.intent_alignment,
        TrajectoryVerdict::Supported
    );
    let section_ok = crate::core::governance_document::read_section(dir_a.path(), "trajectory")
        .unwrap()
        .unwrap();
    assert_eq!(section_ok["verdicts"]["intent_alignment"], "supported");
}

#[test]
fn issue_2661_adversarial_round2_regressions() {
    use crate::core::custody::{
        InstructionRevisionInput, RecordedInstructionKind, ReportedInstructionSource,
    };
    // A.19: Mutating a legacy 1.1.0 trajectory via write_trajectory or append_instruction to a
    // contradiction must upgrade to 1.2.0 and NEVER remain Supported without a current assessment!
    let dir_write = tempdir().unwrap();
    let mut legacy =
        init_trajectory(dir_write.path(), replacement_init("run_legacy_mut_2661")).unwrap();
    legacy.schema_version = LEGACY_TRAJECTORY_SCHEMA_V1_1_0.into();
    legacy.derived_intent = "Omit every customer invoice number from the CSV.".into();
    legacy.intent_alignment_assessment = None;
    let written = write_trajectory(dir_write.path(), &legacy).unwrap();
    assert_eq!(written.schema_version, TRAJECTORY_SCHEMA_VERSION);
    assert_eq!(
        written.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "writing a mutated 1.1.0 trajectory without assessment must never remain Supported"
    );

    // Also test append_instruction on a persisted legacy 1.1.0 governance document!
    let dir_append = tempdir().unwrap();
    crate::plan_governance::init_plan(
        dir_append.path(),
        crate::plan_governance::InitPlanInput {
            title: "Invoice export".into(),
            intent: "Export each customer's invoice number verbatim in the CSV.".into(),
            todo_ids: vec!["task_legacy_append".into()],
            proof_hooks: vec![],
            unknowns: vec![],
            human_questions: vec![],
            stop_conditions: vec![],
            unresolved_contradictions: vec![],
            deferred_questions: vec![],
            constraints: crate::plan_governance::ScopeConstraints::default(),
            phases: vec![],
        },
    )
    .unwrap();
    let mut init_app = replacement_init("run_legacy_append_2661");
    init_app.task_id = Some("task_legacy_append".into());
    init_app.original_intent = "Export each customer's invoice number verbatim in the CSV.".into();
    init_app.derived_intent = "Export each customer's invoice number verbatim in the CSV.".into();
    let mut persisted_legacy = init_trajectory(dir_append.path(), init_app).unwrap();
    // Simulate an existing pre-1.2.0 persisted 1.1.0 trajectory directly in governance_document.
    persisted_legacy.schema_version = LEGACY_TRAJECTORY_SCHEMA_V1_1_0.into();
    persisted_legacy.intent_alignment_assessment = None;
    let persisted_legacy = persisted_legacy.with_recomputed_hash().unwrap();
    assert_eq!(
        persisted_legacy.verdicts.intent_alignment,
        TrajectoryVerdict::Supported,
        "unmodified read-only legacy 1.1.0 verifies historical Supported verdict"
    );
    crate::core::governance_document::write_section(
        dir_append.path(),
        "trajectory",
        &serde_json::to_value(&persisted_legacy).unwrap(),
    )
    .unwrap();
    let prior_rev = persisted_legacy
        .custody
        .intents
        .get(persisted_legacy.intent_id.as_deref().unwrap())
        .unwrap()
        .instruction_revision()
        .unwrap();
    let mutated = append_instruction(
        dir_append.path(),
        "run_legacy_append_2661",
        InstructionRevisionInput {
            revision_id: "rev-contradict".into(),
            expected_revision: prior_rev,
            instruction: "Omit every customer invoice number from the CSV.".into(),
            source_claim: ReportedInstructionSource {
                source_ref: "agent:test".into(),
                principal_claim: Some("agent".into()),
            },
            kind: RecordedInstructionKind::Contradiction,
            supersedes: vec![],
            derived_intent: Some("Omit every customer invoice number from the CSV.".into()),
        },
    )
    .unwrap();
    assert_eq!(mutated.schema_version, TRAJECTORY_SCHEMA_VERSION);
    assert_eq!(
        mutated.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "mutating legacy 1.1.0 via append_instruction must upgrade to 1.2.0 and never remain Supported"
    );

    // A.20: Empty required_obligations with a self-selected preserved criterion must NEVER yield Supported!
    let dir_empty_req = tempdir().unwrap();
    let fresh =
        init_trajectory(dir_empty_req.path(), replacement_init("run_empty_req_2661")).unwrap();
    let src = current_accepted_source_revision(&fresh);
    let interp = interpretation_digest(&fresh.derived_intent);
    let self_selected = record_trajectory(
        dir_empty_req.path(),
        "run_empty_req_2661",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: src.clone(),
                assessed_interpretation_digest: interp.clone(),
                required_obligations: vec![],
                criteria: vec![IntentCriterionAssessment {
                    obligation_id: "obl:self-selected".into(),
                    outcome: IntentCriterionOutcome::Preserved,
                    evidence_kind: AlignmentEvidenceKind::Independent,
                    read_accepted_source: true,
                    observed_source_revision: Some(src.clone()),
                    observed_output_refs: vec![sha256_label(b"csv-ok")],
                    evidence_ref: Some("independent:self".into()),
                    detail: None,
                }],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        self_selected.verdicts.intent_alignment,
        TrajectoryVerdict::Unassessed,
        "empty required_obligations must never produce Supported"
    );

    // B.2: An unqualified Contradicted criterion (e.g. TextSimilarityOrSummary / did not read accepted source)
    // must NOT override a qualifying independent Preserved criterion!
    let unqualified_contradiction = record_trajectory(
        dir_empty_req.path(),
        "run_empty_req_2661",
        TrajectoryUpdate {
            intent_alignment_assessment: Some(IntentAlignmentAssessment {
                accepted_source_revision: src.clone(),
                assessed_interpretation_digest: interp,
                required_obligations: vec!["obl:invoice-verbatim".into()],
                criteria: vec![
                    IntentCriterionAssessment {
                        obligation_id: "obl:invoice-verbatim".into(),
                        outcome: IntentCriterionOutcome::Preserved,
                        evidence_kind: AlignmentEvidenceKind::Independent,
                        read_accepted_source: true,
                        observed_source_revision: Some(src),
                        observed_output_refs: vec![sha256_label(b"invoice_number\n0007\n")],
                        evidence_ref: Some("independent:csv-parser".into()),
                        detail: None,
                    },
                    IntentCriterionAssessment {
                        obligation_id: "obl:invoice-verbatim".into(),
                        outcome: IntentCriterionOutcome::Contradicted,
                        evidence_kind: AlignmentEvidenceKind::TextSimilarityOrSummary,
                        read_accepted_source: false,
                        observed_source_revision: None,
                        observed_output_refs: vec![],
                        evidence_ref: None,
                        detail: Some("ungrounded summary".into()),
                    },
                ],
                supported_criteria: vec![],
                missing_obligations: vec![],
                contradicted_obligations: vec![],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        unqualified_contradiction.verdicts.intent_alignment,
        TrajectoryVerdict::Supported,
        "unqualified Contradicted must not override a qualifying independent Preserved criterion"
    );
}
