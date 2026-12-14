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
