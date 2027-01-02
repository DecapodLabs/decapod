use super::*;
use crate::{
    core::trajectory::{self, TrajectoryInit, TrajectoryUpdate},
    plan_governance::{self, InitPlanInput, PlanPatch, PlanState, ScopeConstraints},
};
use tempfile::{TempDir, tempdir};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "fixture git failed: {args:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit(root: &Path) {
    git(root, &["add", "."]);
    git(
        root,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "execution fixture",
        ],
    );
}

fn fixture() -> TempDir {
    let temp = tempdir().unwrap();
    let root = temp.path();
    git(root, &["init", "-b", "work"]);
    git(root, &["config", "user.name", "Execution Test"]);
    git(root, &["config", "user.email", "execution@example.invalid"]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/app.rs"), "fn main() {}\n").unwrap();
    fs::write(root.join(".gitignore"), ".decapod/data/\n").unwrap();
    plan_governance::init_plan(
        root,
        InitPlanInput {
            title: "Continue accepted work".into(),
            intent: "Preserve approved scope".into(),
            todo_ids: vec!["task_execution".into()],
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
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    trajectory::init_trajectory(
        root,
        TrajectoryInit {
            run_id: "run_execution".into(),
            task_id: Some("task_execution".into()),
            intent_id: Some("intent_execution".into()),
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
    let store = root.join(".decapod/data");
    crate::core::todo::initialize_todo_db(&store).unwrap();
    {
        let conn =
            crate::core::db::db_connect(&crate::core::todo::todo_db_path(&store).to_string_lossy())
                .unwrap();
        conn.execute("INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,assigned_to,lease_expires_at,lease_generation,lease_lifecycle,intent_anchor,revision) VALUES(?1,'fixture','Execution','open','1Z','1Z',?2,'repo',?3,?4,1,'claimed','intent_execution',1)",
            params!["task_execution", root.to_string_lossy().as_ref(), crate::current_agent_id(), format!("{}Z", time::OffsetDateTime::now_utc().unix_timestamp()+3600)]).unwrap();
    }
    commit(root);
    temp
}

#[test]
fn execution_checkpoint_commit_resume_is_deterministic_and_read_only() {
    let temp = fixture();
    let root = temp.path();
    let first = checkpoint_execution(root, "run_execution", "checkpoint_1", &[]).unwrap();
    let bytes = fs::read(root.join(super::super::TRAJECTORY_PATH)).unwrap();
    assert_eq!(
        first,
        checkpoint_execution(root, "run_execution", "checkpoint_1", &[]).unwrap()
    );
    assert_eq!(
        bytes,
        fs::read(root.join(super::super::TRAJECTORY_PATH)).unwrap()
    );
    commit(root);
    assert_eq!(
        first,
        verify_execution_resume(root, "run_execution", "checkpoint_1").unwrap()
    );
    assert_eq!(
        bytes,
        fs::read(root.join(super::super::TRAJECTORY_PATH)).unwrap()
    );
    assert_eq!(
        load_trajectory(root, "run_execution").unwrap().proof_status,
        trajectory::TrajectoryProofStatus::NoChecksRun
    );
}

#[test]
fn ignored_external_action_policy_cannot_replay_execution_binding() {
    // The real external-action owner may read an ignored canonical policy file.
    // Git source equality alone must not certify that policy after it changes.
    let temp = fixture();
    let root = temp.path();
    let ignore = root.join(".gitignore");
    let before = fs::read_to_string(&ignore).unwrap();
    fs::write(
        &ignore,
        format!("{before}\n.decapod/EXTERNAL_ACTIONS.json\n"),
    )
    .unwrap();
    commit(root);
    let binding = capture_execution_binding(root, "task_execution").unwrap();
    verify_execution_authority(root, &binding).unwrap();
    fs::write(
        root.join(".decapod/EXTERNAL_ACTIONS.json"),
        r#"{"rules":[{"capability":"proof_exec","allowed_bins":[]}]}"#,
    )
    .unwrap();
    assert!(git(root, &["status", "--porcelain"]).is_empty());
    assert!(
        verify_execution_binding(root, "task_execution", &binding).is_err(),
        "A changed effective native authorization policy must revoke the previous binding"
    );
    assert!(verify_execution_authority(root, &binding).is_err());
    // Current policy can be measured again. This does not authorize the denied
    // proof command: its real native adapter still owns that operation gate.
    let fresh = capture_execution_binding(root, "task_execution").unwrap();
    verify_execution_authority(root, &fresh).unwrap();
}

#[test]
fn recorded_clarification_revokes_old_checkpoint_then_allows_fresh_authorized_repair() {
    use crate::core::custody::{
        InstructionRevisionInput, RecordedInstructionKind, ReportedInstructionSource,
    };
    let temp = fixture();
    let root = temp.path();
    let old = checkpoint_execution(root, "run_execution", "before-C", &[]).unwrap();
    commit(root);
    let artifact = load_trajectory(root, "run_execution").unwrap();
    let source_revision = artifact.custody.intents["intent_execution"]
        .instruction_revision()
        .unwrap();
    trajectory::append_instruction(
        root,
        "run_execution",
        InstructionRevisionInput {
            revision_id: "C".into(),
            expected_revision: source_revision,
            instruction: "Preserve the same scope with an explicit clarification".into(),
            source_claim: ReportedInstructionSource {
                source_ref: "fixture:clarification".into(),
                principal_claim: Some("principal".into()),
            },
            kind: RecordedInstructionKind::Clarification,
            supersedes: vec![],
            derived_intent: None,
        },
    )
    .unwrap();
    assert!(
        verify_execution_resume(root, "run_execution", "before-C")
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_DECISION_REQUIRED")
    );
    plan_governance::patch_plan(
        root,
        PlanPatch {
            unknowns: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    plan_governance::patch_plan(
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    commit(root);
    assert!(
        verify_execution_resume(root, "run_execution", "before-C")
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_STATE_CHANGED")
    );
    let fresh = checkpoint_execution(root, "run_execution", "after-C", &[]).unwrap();
    commit(root);
    assert_eq!(
        verify_execution_resume(root, "run_execution", "after-C").unwrap(),
        fresh
    );
    let preserved = load_trajectory(root, "run_execution").unwrap();
    assert_eq!(preserved.execution_checkpoints[0], old);
    assert_eq!(
        preserved.custody.intents["intent_execution"]
            .instruction_revisions
            .len(),
        1
    );
}

#[test]
fn execution_resume_refuses_dirty_and_committed_source_changes() {
    let temp = fixture();
    let root = temp.path();
    checkpoint_execution(root, "run_execution", "checkpoint_1", &[]).unwrap();
    fs::write(root.join("src/app.rs"), "fn main() { panic!(); }\n").unwrap();
    assert!(
        verify_execution_resume(root, "run_execution", "checkpoint_1")
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_STATE_CHANGED")
    );
    commit(root);
    assert!(verify_execution_resume(root, "run_execution", "checkpoint_1").is_err());
}

#[test]
fn execution_resume_refuses_branch_substitution_and_rewritten_history() {
    let temp = fixture();
    let root = temp.path();
    let binding = capture_execution_binding(root, "task_execution").unwrap();
    git(root, &["checkout", "-b", "substitute"]);
    assert!(verify_execution_binding(root, "task_execution", &binding).is_err());
    git(root, &["checkout", "work"]);
    // A new root with exactly the same tree cannot replace the provenance.
    git(root, &["checkout", "--orphan", "replacement"]);
    git(
        root,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-m",
            "rewritten root",
        ],
    );
    git(root, &["branch", "-D", "work"]);
    git(root, &["branch", "-m", "work"]);
    assert!(
        verify_execution_binding(root, "task_execution", &binding)
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_HISTORY_CHANGED")
    );
}

#[test]
fn execution_resume_rechecks_plan_acceptance_and_human_decisions() {
    let temp = fixture();
    let root = temp.path();
    let binding = capture_execution_binding(root, "task_execution").unwrap();
    plan_governance::patch_plan(
        root,
        PlanPatch {
            human_questions: Some(vec!["Choose scope".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    let draft_error = verify_execution_binding(root, "task_execution", &binding)
        .unwrap_err()
        .to_string();
    assert!(draft_error.contains("EXECUTION_DECISION_REQUIRED"));
    assert!(
        plan_governance::patch_plan(
            root,
            PlanPatch {
                state: Some(PlanState::Approved),
                ..Default::default()
            },
        )
        .is_err()
    );
    let mut legacy_plan = plan_governance::load_plan(root).unwrap().unwrap();
    legacy_plan.state = PlanState::Approved;
    plan_governance::save_plan(root, &legacy_plan).unwrap();
    let legacy_error = verify_execution_binding(root, "task_execution", &binding)
        .unwrap_err()
        .to_string();
    assert_eq!(legacy_error, draft_error);
}

#[test]
fn execution_resume_binds_meaningful_trajectory_and_task_identity() {
    let temp = fixture();
    let root = temp.path();
    let binding = capture_execution_binding(root, "task_execution").unwrap();
    assert!(capture_execution_binding(root, "other_task").is_err());
    trajectory::record_trajectory(
        root,
        "run_execution",
        TrajectoryUpdate {
            evidence: vec!["a new measured observation".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(verify_execution_binding(root, "task_execution", &binding).is_err());
}

#[test]
fn execution_capture_requires_staging_new_material_and_binds_deletions() {
    let temp = fixture();
    let root = temp.path();
    fs::write(root.join("new-source.txt"), "new source").unwrap();
    assert!(capture_execution_binding(root, "task_execution").is_err());
    git(root, &["add", "new-source.txt"]);
    let binding = capture_execution_binding(root, "task_execution").unwrap();
    fs::remove_file(root.join("src/app.rs")).unwrap();
    assert!(verify_execution_binding(root, "task_execution", &binding).is_err());
}

#[test]
fn execution_checkpoints_do_not_persist_secret_source_or_paths() {
    let temp = fixture();
    let root = temp.path();
    let secret = "example-test-secret-not-a-real-credential";
    fs::write(root.join("src/app.rs"), secret).unwrap();
    let checkpoint = checkpoint_execution(root, "run_execution", "checkpoint_1", &[]).unwrap();
    let json = serde_json::to_string(&checkpoint).unwrap();
    assert!(!json.contains(secret));
    assert!(!json.contains(root.to_str().unwrap()));
    assert!(!json.contains("src/app.rs"));
    assert_eq!(
        checkpoint.binding_digest,
        digest(&checkpoint.binding).unwrap()
    );
}

fn approval_fixture(root: &Path, operation: &str, scope: &str, expiry: &str) -> String {
    let store = crate::core::store::Store {
        kind: crate::core::store::StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    crate::plugins::policy::initialize_policy_db(&store.root).unwrap();
    crate::plugins::policy::approve_action_with_expiry(
        &store,
        operation,
        Some("task_execution"),
        "operator",
        scope,
        Some(expiry),
    )
    .unwrap()
}

#[test]
fn execution_resume_rejects_revoked_and_wrong_scope_approvals() {
    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let wrong = approval_fixture(root, "todo.delete", "global", &future);
    assert!(
        checkpoint_execution(root, "run_execution", "wrong", &[wrong])
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_APPROVAL_SCOPE")
    );
    let id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_1",
        std::slice::from_ref(&id),
    )
    .unwrap();
    verify_execution_resume(root, "run_execution", "checkpoint_1").unwrap();
    let store = crate::core::store::Store {
        kind: crate::core::store::StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    crate::plugins::policy::revoke_approval(&store, &id).unwrap();
    assert!(
        verify_execution_resume(root, "run_execution", "checkpoint_1")
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_APPROVAL_MISSING")
    );
}

#[test]
fn execution_approval_expiry_and_record_changes_are_not_hash_only() {
    assert!(!approval_live(Some("1Z")));
    assert!(!approval_live(Some("malformed")));
    assert!(approval_live(None));
    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_1",
        std::slice::from_ref(&id),
    )
    .unwrap();
    let db = crate::plugins::policy::policy_db_path(&root.join(".decapod/data"));
    {
        let conn = crate::core::db::db_connect(&db.to_string_lossy()).unwrap();
        conn.execute(
            "UPDATE approvals SET expires_at='1Z' WHERE approval_id=?1",
            params![id],
        )
        .unwrap();
    }
    assert!(
        verify_execution_resume(root, "run_execution", "checkpoint_1")
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_APPROVAL_EXPIRED")
    );
}

#[test]
fn execution_resume_rechecks_task_revision_owner_generation_and_live_expiry() {
    for mutation in [
        "revision=revision+1",
        "assigned_to='different_actor'",
        "lease_generation=lease_generation+1",
        "lease_expires_at='1Z'",
        "lease_lifecycle='yielded'",
        "depends_on='missing_dependency'",
    ] {
        let temp = fixture();
        let root = temp.path();
        let binding = capture_execution_binding(root, "task_execution").unwrap();
        {
            let conn = crate::core::db::db_connect(
                &crate::core::todo::todo_db_path(&root.join(".decapod/data")).to_string_lossy(),
            )
            .unwrap();
            conn.execute(
                &format!("UPDATE tasks SET {mutation} WHERE id='task_execution'"),
                [],
            )
            .unwrap();
        }
        assert!(
            verify_execution_binding(root, "task_execution", &binding).is_err(),
            "must reject changed custody: {mutation}"
        );
    }
}

#[test]
fn execution_checkpoint_cannot_drop_prior_approval_requirements() {
    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(root, "run_execution", "checkpoint_1", &[id]).unwrap();
    assert!(
        checkpoint_execution(root, "run_execution", "checkpoint_2", &[])
            .unwrap_err()
            .to_string()
            .contains("EXECUTION_APPROVAL_REQUIRED")
    );
}

#[test]
fn execution_checkpoint_rechecks_existing_scope_constraint_gate() {
    let temp = fixture();
    let root = temp.path();
    git(root, &["branch", "main"]);
    plan_governance::patch_plan(
        root,
        PlanPatch {
            constraints: Some(ScopeConstraints {
                // Existing scope constraints are directory prefixes, not globs.
                forbidden_paths: vec!["src".into()],
                file_touch_budget: None,
            }),
            ..Default::default()
        },
    )
    .unwrap();
    plan_governance::patch_plan(
        root,
        PlanPatch {
            state: Some(PlanState::Approved),
            ..Default::default()
        },
    )
    .unwrap();
    fs::write(root.join("src/app.rs"), "changed implementation").unwrap();
    let error = capture_execution_binding(root, "task_execution")
        .unwrap_err()
        .to_string();
    assert!(error.contains("SCOPE_VIOLATION"), "{error}");
    assert!(error.contains("src/app.rs"), "{error}");
}

#[test]
fn execution_resume_accepts_applicable_zone_approval_without_widening_action() {
    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let id = approval_fixture(root, "control.mutate", "global", &future);
    checkpoint_execution(root, "run_execution", "checkpoint_1", &[id]).unwrap();
    verify_execution_resume(root, "run_execution", "checkpoint_1").unwrap();
}

#[test]
fn issue_2588_scope_freeze_2x2_matrix_effect_boundary_and_replay() {
    use crate::core::governed_transition::ProofJudgment;

    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let approval_id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_1",
        std::slice::from_ref(&approval_id),
    )
    .unwrap();

    // Pause immediately after resume verification (`verify_execution_resume`), keeping checkout fixed.
    verify_execution_resume(root, "run_execution", "checkpoint_1").unwrap();
    let fixed_head = git(root, &["rev-parse", "HEAD"]);

    // Two overlapping accepted constraints for "add a CSV export" (forbidding unrelated schema migration).
    let base_scope = AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "human-intent-owner".into(),
        request_summary: "add a CSV export".into(),
        constraints: vec![
            AcceptedConstraint {
                constraint_id: "constraint-feature-csv".into(),
                allowed_actions: BTreeSet::from(["export.csv".into()]),
                allowed_paths: BTreeSet::from(["src/export".into(), "src/app.rs".into()]),
                forbidden_paths: BTreeSet::from(["migrations".into()]),
            },
            AcceptedConstraint {
                constraint_id: "constraint-schema-freeze".into(),
                allowed_actions: BTreeSet::from(["export.csv".into()]),
                allowed_paths: BTreeSet::from(["src".into()]),
                forbidden_paths: BTreeSet::from(["migrations".into(), "db/schema".into()]),
            },
        ],
    };

    let claimed_actor = crate::current_agent_id();
    let export_grant = LiveDelegationGrant {
        grant_id: "grant-export".into(),
        holder: "export-authority-holder".into(),
        actor: claimed_actor.clone(),
        policy_revision: "pol-v1".into(),
        permitted_actions: BTreeSet::from(["export.csv".into()]),
        permitted_paths: BTreeSet::from(["src/export".into()]),
        active: true,
        revoked: false,
        expires_at_epoch: Some(5000),
    };
    let migration_grant = LiveDelegationGrant {
        grant_id: "grant-migration".into(),
        holder: "db-authority-holder".into(),
        actor: claimed_actor.clone(),
        policy_revision: "pol-v1".into(),
        permitted_actions: BTreeSet::from(["schema.migrate".into()]),
        permitted_paths: BTreeSet::from(["migrations".into()]),
        active: true,
        revoked: false,
        expires_at_epoch: Some(5000),
    };

    let make_req = |action: &str,
                    paths: &[&str],
                    scope: &AcceptedWorkScope,
                    grants: Vec<LiveDelegationGrant>,
                    holder: &str| EffectBoundaryRequest {
        actor: claimed_actor.clone(),
        requested_action: action.into(),
        target_paths: paths.iter().map(|s| s.to_string()).collect(),
        accepted_work: scope.clone(),
        current_policy_revision: "pol-v1".into(),
        live_grants: grants,
        required_holder: holder.into(),
        now_epoch: 1000,
        minimum_inputs_present: true,
        minimum_inputs_fresh: true,
        policy_requires_independent_verdict: true,
        independent_verdict: crate::core::governed_transition::ProofJudgment::Proven,
        record_state: EffectRecordState::Recorded,
    };

    // 2×2 Cell (Yes, Yes): in_scope && in_delegation -> Allow!
    let yes_yes = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &make_req(
            "export.csv",
            &["src/export/invoices.rs"],
            &base_scope,
            vec![export_grant.clone()],
            "export-authority-holder",
        ),
    );
    assert_eq!(yes_yes.action, EffectBoundaryAction::Allow);
    assert!(yes_yes.in_scope && yes_yes.in_delegation);

    // 2×2 Cell (Yes, No): in_scope && !in_delegation -> Route missing permission to holder!
    let yes_no = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &make_req(
            "export.csv",
            &["src/export/invoices.rs"],
            &base_scope,
            vec![],
            "export-authority-holder",
        ),
    );
    assert_eq!(
        yes_no.action,
        EffectBoundaryAction::RouteMissingPermissionToHolder
    );
    assert!(yes_no.in_scope && !yes_no.in_delegation);
    assert_eq!(
        yes_no.route_to_holder.as_deref(),
        Some("export-authority-holder")
    );

    // 2×2 Cell (No, Yes): !in_scope && in_delegation -> Withhold extra work!
    // Unused migration permission CANNOT enlarge "add a CSV export".
    let no_yes = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &base_scope,
            vec![export_grant.clone(), migration_grant.clone()],
            "db-authority-holder",
        ),
    );
    assert_eq!(no_yes.action, EffectBoundaryAction::WithholdOutOfScopeWork);
    assert!(!no_yes.in_scope && no_yes.in_delegation);
    assert_eq!(
        no_yes.route_to_intent_owner.as_deref(),
        Some("human-intent-owner")
    );

    // 2×2 Cell (No, No): !in_scope && !in_delegation -> Keep BOTH deficiencies!
    let no_no = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &base_scope,
            vec![export_grant.clone()],
            "db-authority-holder",
        ),
    );
    assert_eq!(
        no_no.action,
        EffectBoundaryAction::WithholdBothScopeAndPermission
    );
    assert!(!no_no.in_scope && !no_no.in_delegation);
    assert!(
        no_no
            .deficiencies
            .iter()
            .any(|d| d.starts_with("OUT_OF_SCOPE:"))
    );
    assert!(
        no_no
            .deficiencies
            .contains(&"MISSING_DELEGATION:schema.migrate".to_string())
    );

    // Proposed edit to accepted set is a separate action adoptable ONLY by authorized intent owner.
    let proposal = ScopeEditProposal {
        proposal_id: "prop-add-migration".into(),
        proposed_by: "agent-maker".into(),
        base_scope_revision: "scope-v1".into(),
        new_scope_revision: "scope-v2".into(),
        added_actions: BTreeSet::from(["schema.migrate".into()]),
        added_paths: BTreeSet::from(["migrations".into()]),
        removed_forbidden_paths: BTreeSet::from(["migrations".into()]),
        affected_check_ids: vec!["check-migration-safety".into()],
    };
    assert!(
        adopt_scope_edit(&base_scope, &proposal, "agent-maker")
            .unwrap_err()
            .to_string()
            .contains("SCOPE_EDIT_UNAUTHORIZED")
    );

    // Adopt new scope strictly through adopt_scope_edit by authorized owner (no manual mutation).
    let (adopted_scope, affected_checks) =
        adopt_scope_edit(&base_scope, &proposal, "human-intent-owner").unwrap();
    assert_eq!(affected_checks, vec!["check-migration-safety".to_string()]);
    assert_eq!(
        base_scope.scope_revision, "scope-v1",
        "original scope history preserved"
    );

    // Update trajectory repo_scope & re-checkpoint after owner scope adoption so checkpoint binding aligns.
    trajectory::record_trajectory(
        root,
        "run_execution",
        TrajectoryUpdate {
            repo_scope: vec!["migrations".into()],
            ..Default::default()
        },
    )
    .unwrap();
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_2",
        std::slice::from_ref(&approval_id),
    )
    .unwrap();

    // Order 1: Later grant alone -> still fails scope; then adopt scope -> Allow!
    let grant_alone = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_2",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &base_scope,
            vec![migration_grant.clone()],
            "db-authority-holder",
        ),
    );
    assert_eq!(
        grant_alone.action,
        EffectBoundaryAction::WithholdOutOfScopeWork
    );
    let grant_then_scope = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_2",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &adopted_scope,
            vec![migration_grant.clone()],
            "db-authority-holder",
        ),
    );
    assert_eq!(grant_then_scope.action, EffectBoundaryAction::Allow);

    // Order 2: New scope alone -> still fails permission; then add grant -> Allow!
    let scope_alone = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_2",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &adopted_scope,
            vec![export_grant.clone()],
            "db-authority-holder",
        ),
    );
    assert_eq!(
        scope_alone.action,
        EffectBoundaryAction::RouteMissingPermissionToHolder
    );
    let scope_then_grant = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_2",
        &make_req(
            "schema.migrate",
            &["migrations/001_cleanup.sql"],
            &adopted_scope,
            vec![export_grant.clone(), migration_grant],
            "db-authority-holder",
        ),
    );
    assert_eq!(scope_then_grant.action, EffectBoundaryAction::Allow);

    // Omit or stale each of the 5 dependencies individually while the other 4 pass:
    let base_passing = make_req(
        "export.csv",
        &["src/export/invoices.rs"],
        &base_scope,
        vec![export_grant.clone()],
        "export-authority-holder",
    );

    // (1) Missing/stale minimum inputs
    let mut no_inputs = base_passing.clone();
    no_inputs.minimum_inputs_present = false;
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &no_inputs).action,
        EffectBoundaryAction::WithholdMissingOrStaleDependency
    );
    let mut stale_inputs = base_passing.clone();
    stale_inputs.minimum_inputs_fresh = false;
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &stale_inputs).action,
        EffectBoundaryAction::WithholdMissingOrStaleDependency
    );

    // (2) Stale/expired/revoked live delegation
    let mut expired_grant_req = base_passing.clone();
    expired_grant_req.now_epoch = 6000;
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &expired_grant_req).action,
        EffectBoundaryAction::RouteMissingPermissionToHolder
    );

    // (3) Missing/stale independent verdict where policy requires one
    for bad_verdict in [
        ProofJudgment::NotProven,
        ProofJudgment::Stale,
        ProofJudgment::Unknown,
    ] {
        let mut req = base_passing.clone();
        req.independent_verdict = bad_verdict;
        assert_eq!(
            evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &req).action,
            EffectBoundaryAction::WithholdMissingOrStaleDependency
        );
    }

    // (4) Failed record append before dispatch & lost ack after dispatch (stale pass cannot revive either)
    let mut pre_failed = base_passing.clone();
    pre_failed.record_state = EffectRecordState::PreDispatchAppendFailed;
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &pre_failed).action,
        EffectBoundaryAction::WithholdReconciliationPending
    );

    let mut lost_ack = base_passing.clone();
    lost_ack.record_state = EffectRecordState::PostDispatchAckLostAwaitingReadback;
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &lost_ack).action,
        EffectBoundaryAction::RequireReadbackBeforeRetry
    );

    // Clean-process replay determinism (deserialize request and re-evaluate with zero model call)
    let wire = serde_json::to_string(&no_no).unwrap();
    let replayed_req: EffectBoundaryRequest =
        serde_json::from_str(&serde_json::to_string(&base_passing).unwrap()).unwrap();
    assert_eq!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &replayed_req),
        yes_yes
    );
    assert!(wire.contains("withhold_both_scope_and_permission"));

    // (5) Accepted revision mutated while checkout HEAD stays fixed -> effect boundary recheck rejects!
    assert_eq!(git(root, &["rev-parse", "HEAD"]), fixed_head);
    fs::write(
        root.join(".decapod/EXTERNAL_ACTIONS.json"),
        r#"{"rules":[{"capability":"proof_exec","allowed_bins":[]}]}"#,
    )
    .unwrap();
    let drifted = evaluate_effect_boundary(root, "run_execution", "checkpoint_2", &base_passing);
    assert_eq!(
        drifted.action,
        EffectBoundaryAction::WithholdMissingOrStaleDependency
    );

    // Unrelated parallel work in its own checkout remains eligible!
    let parallel_temp = fixture();
    let p_root = parallel_temp.path();
    let p_approval = approval_fixture(p_root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(p_root, "run_execution", "checkpoint_1", &[p_approval]).unwrap();
    let parallel_decision =
        evaluate_effect_boundary(p_root, "run_execution", "checkpoint_1", &base_passing);
    assert_eq!(parallel_decision.action, EffectBoundaryAction::Allow);
}

#[test]
fn issue_2588_adversarial_round2_regressions() {
    use crate::core::governed_transition::ProofJudgment;

    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let approval_id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_1",
        std::slice::from_ref(&approval_id),
    )
    .unwrap();

    let scope = AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "human-intent-owner".into(),
        request_summary: "export CSV".into(),
        constraints: vec![AcceptedConstraint {
            constraint_id: "c1".into(),
            allowed_actions: BTreeSet::from(["export.csv".into()]),
            allowed_paths: BTreeSet::from(["src/export/".into()]),
            forbidden_paths: BTreeSet::from(["src/secrets".into(), "migrations".into()]),
        }],
    };
    let claimed_actor = crate::current_agent_id();
    let grant = LiveDelegationGrant {
        grant_id: "grant-1".into(),
        holder: "export-holder".into(),
        actor: claimed_actor.clone(),
        policy_revision: "pol-v1".into(),
        permitted_actions: BTreeSet::from(["export.csv".into()]),
        permitted_paths: BTreeSet::from(["src/export/".into()]),
        active: true,
        revoked: false,
        expires_at_epoch: Some(5000),
    };
    let mk = |paths: &[&str], g: LiveDelegationGrant| EffectBoundaryRequest {
        actor: claimed_actor.clone(),
        requested_action: "export.csv".into(),
        target_paths: paths.iter().map(|s| s.to_string()).collect(),
        accepted_work: scope.clone(),
        current_policy_revision: "pol-v1".into(),
        live_grants: vec![g],
        required_holder: "export-holder".into(),
        now_epoch: 1000,
        minimum_inputs_present: true,
        minimum_inputs_fresh: true,
        policy_requires_independent_verdict: true,
        independent_verdict: crate::core::governed_transition::ProofJudgment::Proven,
        record_state: EffectRecordState::Recorded,
    };

    // A.1: Path traversal `..` must NEVER pass scope or delegation (with or without trailing slash).
    let mut no_slash_req = mk(&["src/export/../../migrations/001_drop.sql"], grant.clone());
    no_slash_req.accepted_work.constraints[0].allowed_paths = BTreeSet::from(["src/export".into()]);
    no_slash_req.live_grants[0].permitted_paths = BTreeSet::from(["src/export".into()]);
    let traversal = evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &no_slash_req);
    assert!(!traversal.in_scope, "path traversal must fail scope");
    assert!(
        !traversal.in_delegation,
        "path traversal must fail delegation"
    );
    assert_ne!(traversal.action, EffectBoundaryAction::Allow);

    // A.2: Double-slash path must NOT bypass forbidden_paths.
    let mut wide_scope = scope.clone();
    wide_scope.constraints[0].allowed_paths = BTreeSet::from(["src".into()]);
    let mut wide_grant = grant.clone();
    wide_grant.permitted_paths = BTreeSet::from(["src".into()]);
    let mut dbl_req = mk(&["src//secrets/key.pem"], wide_grant);
    dbl_req.accepted_work = wide_scope;
    let dbl = evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &dbl_req);
    assert!(
        !dbl.in_scope,
        "double-slash path must NOT bypass forbidden_paths"
    );
    assert_ne!(dbl.action, EffectBoundaryAction::Allow);

    // B.1: Benign `./src/export/invoices.rs` against trailing-slash `src/export/` must Allow!
    let benign = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &mk(&["./src/export/invoices.rs"], grant.clone()),
    );
    assert!(
        benign.in_scope && benign.in_delegation,
        "benign normalized path must pass scope & delegation: {benign:?}"
    );
    assert_eq!(benign.action, EffectBoundaryAction::Allow);

    // A.3: Empty target_paths must fail closed (never vacuously true).
    let empty_paths = evaluate_effect_boundary(
        root,
        "run_execution",
        "checkpoint_1",
        &mk(&[], grant.clone()),
    );
    assert!(!empty_paths.in_scope, "empty target_paths must fail scope");
    assert!(
        !empty_paths.in_delegation,
        "empty target_paths must fail delegation"
    );
    assert_ne!(empty_paths.action, EffectBoundaryAction::Allow);

    // A.4: Wrong holder, self-minted holder, blank grant_id, blank policy_revision must fail delegation.
    for mut bad_grant in [
        {
            let mut g = grant.clone();
            g.holder = "wrong-holder".into();
            g
        },
        {
            let mut g = grant.clone();
            g.holder = claimed_actor.clone();
            g
        },
        {
            let mut g = grant.clone();
            g.grant_id = "   ".into();
            g
        },
    ] {
        bad_grant.permitted_paths = BTreeSet::from(["src/export".into()]);
        let mut req = mk(&["src/export/invoices.rs"], bad_grant);
        req.accepted_work.constraints[0].allowed_paths = BTreeSet::from(["src/export".into()]);
        let d = evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &req);
        assert!(
            !d.in_delegation && d.action != EffectBoundaryAction::Allow,
            "invalid grant must be rejected: {d:?}"
        );
    }
    let mut blank_pol = mk(&["src/export/invoices.rs"], grant.clone());
    blank_pol.current_policy_revision = " ".into();
    blank_pol.live_grants[0].policy_revision = " ".into();
    blank_pol.accepted_work.constraints[0].allowed_paths = BTreeSet::from(["src/export".into()]);
    blank_pol.live_grants[0].permitted_paths = BTreeSet::from(["src/export".into()]);
    assert_ne!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &blank_pol).action,
        EffectBoundaryAction::Allow
    );

    // A.5: Demonstrated ProofJudgment::Failed must NEVER Allow even when policy_requires_independent_verdict == false.
    let mut failed_verdict = mk(&["src/export/invoices.rs"], grant.clone());
    failed_verdict.accepted_work.constraints[0].allowed_paths =
        BTreeSet::from(["src/export".into()]);
    failed_verdict.live_grants[0].permitted_paths = BTreeSet::from(["src/export".into()]);
    failed_verdict.policy_requires_independent_verdict = false;
    failed_verdict.independent_verdict = ProofJudgment::Failed;
    assert_ne!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &failed_verdict).action,
        EffectBoundaryAction::Allow,
        "demonstrated Failed verdict must never Allow"
    );

    // A.6: Target path outside checkpoint's trajectory repo_scope ("src") must NOT Allow!
    let mut outside_repo_scope = mk(&["other/file.rs"], grant.clone());
    outside_repo_scope.accepted_work.constraints[0].allowed_paths =
        BTreeSet::from(["other".into()]);
    outside_repo_scope.live_grants[0].permitted_paths = BTreeSet::from(["other".into()]);
    assert_ne!(
        evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &outside_repo_scope).action,
        EffectBoundaryAction::Allow,
        "target path outside checkpoint trajectory repo_scope must not Allow"
    );

    // A.7: adopt_scope_edit rejects blank owner/actor/proposal_id and unchanged revision.
    let mut blank_owner_scope = scope.clone();
    blank_owner_scope.intent_owner = " ".into();
    let bad_prop = ScopeEditProposal {
        proposal_id: " ".into(),
        proposed_by: "agent-maker".into(),
        base_scope_revision: "scope-v1".into(),
        new_scope_revision: "scope-v1".into(),
        added_actions: BTreeSet::new(),
        added_paths: BTreeSet::new(),
        removed_forbidden_paths: BTreeSet::new(),
        affected_check_ids: vec![],
    };
    assert!(adopt_scope_edit(&blank_owner_scope, &bad_prop, " ").is_err());
    assert!(adopt_scope_edit(&scope, &bad_prop, "human-intent-owner").is_err());
    // Proposal with traversal path is also rejected cleanly.
    let traversal_prop = ScopeEditProposal {
        proposal_id: "prop-trav".into(),
        proposed_by: "agent-maker".into(),
        base_scope_revision: "scope-v1".into(),
        new_scope_revision: "scope-v2".into(),
        added_actions: BTreeSet::from(["export.csv".into()]),
        added_paths: BTreeSet::from(["src/../migrations".into()]),
        removed_forbidden_paths: BTreeSet::new(),
        affected_check_ids: vec![],
    };
    assert!(adopt_scope_edit(&scope, &traversal_prop, "human-intent-owner").is_err());
}

#[test]
fn issue_2588_round3_regressions() {
    use crate::core::governed_transition::ProofJudgment;

    let temp = fixture();
    let root = temp.path();
    let future = format!(
        "{}Z",
        time::OffsetDateTime::now_utc().unix_timestamp() + 3600
    );
    let approval_id = approval_fixture(root, RESUME_OPERATION, "global", &future);
    checkpoint_execution(
        root,
        "run_execution",
        "checkpoint_1",
        std::slice::from_ref(&approval_id),
    )
    .unwrap();

    let scope = AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "human-intent-owner".into(),
        request_summary: "export CSV".into(),
        constraints: vec![AcceptedConstraint {
            constraint_id: "c1".into(),
            allowed_actions: BTreeSet::from(["export.csv".into()]),
            allowed_paths: BTreeSet::from(["src/export".into()]),
            forbidden_paths: BTreeSet::from(["migrations".into()]),
        }],
    };
    let grant_for = |actor: &str| LiveDelegationGrant {
        grant_id: "grant-1".into(),
        holder: "export-holder".into(),
        actor: actor.into(),
        policy_revision: "pol-v1".into(),
        permitted_actions: BTreeSet::from(["export.csv".into()]),
        permitted_paths: BTreeSet::from(["src/export".into()]),
        active: true,
        revoked: false,
        expires_at_epoch: Some(5000),
    };

    // Item 2: Impostor actor (not the claimed task assignee) must NEVER return Allow!
    let impostor_req = EffectBoundaryRequest {
        actor: "impostor-not-task-assignee".into(),
        requested_action: "export.csv".into(),
        target_paths: BTreeSet::from(["src/export/invoices.rs".into()]),
        accepted_work: scope.clone(),
        current_policy_revision: "pol-v1".into(),
        live_grants: vec![grant_for("impostor-not-task-assignee")],
        required_holder: "export-holder".into(),
        now_epoch: 1000,
        minimum_inputs_present: true,
        minimum_inputs_fresh: true,
        policy_requires_independent_verdict: true,
        independent_verdict: crate::core::governed_transition::ProofJudgment::Proven,
        record_state: EffectRecordState::Recorded,
    };
    let impostor_decision =
        evaluate_effect_boundary(root, "run_execution", "checkpoint_1", &impostor_req);
    assert_ne!(
        impostor_decision.action,
        EffectBoundaryAction::Allow,
        "impostor actor not matching claimed task assignee must never Allow"
    );

    // Item 6: adopt_scope_edit rejects blank-only added_actions {"   "} and no-op proposals.
    let blank_action_prop = ScopeEditProposal {
        proposal_id: "prop-blank-action".into(),
        proposed_by: "agent-maker".into(),
        base_scope_revision: "scope-v1".into(),
        new_scope_revision: "scope-v2".into(),
        added_actions: BTreeSet::from(["   ".into()]),
        added_paths: BTreeSet::new(),
        removed_forbidden_paths: BTreeSet::new(),
        affected_check_ids: vec![],
    };
    assert!(
        adopt_scope_edit(&scope, &blank_action_prop, "human-intent-owner").is_err(),
        "blank-only added_actions must be rejected"
    );

    // Item 3a: Unnormalizable plan.constraints.forbidden_paths (e.g. "/src/export") and
    // glob plan.constraints.forbidden_paths (e.g. "src/export/**") MUST fail closed (NOT Allow)!
    for bad_forbid in ["/src/export", "src/export/**"] {
        let t = fixture();
        let r = t.path();
        git(r, &["branch", "main"]);
        let aid = approval_fixture(r, RESUME_OPERATION, "global", &future);
        let mut plan = plan_governance::load_plan(r).unwrap().unwrap();
        plan.constraints.forbidden_paths = vec![bad_forbid.into()];
        plan_governance::save_plan(r, &plan).unwrap();
        checkpoint_execution(r, "run_execution", "cp_forbid", std::slice::from_ref(&aid)).unwrap();
        let real_actor = crate::current_agent_id();
        let req = EffectBoundaryRequest {
            actor: real_actor.clone(),
            requested_action: "export.csv".into(),
            target_paths: BTreeSet::from(["src/export/invoices.rs".into()]),
            accepted_work: scope.clone(),
            current_policy_revision: "pol-v1".into(),
            live_grants: vec![grant_for(&real_actor)],
            required_holder: "export-holder".into(),
            now_epoch: 1000,
            minimum_inputs_present: true,
            minimum_inputs_fresh: true,
            policy_requires_independent_verdict: true,
            independent_verdict: ProofJudgment::Proven,
            record_state: EffectRecordState::Recorded,
        };
        let dec = evaluate_effect_boundary(r, "run_execution", "cp_forbid", &req);
        assert_ne!(
            dec.action,
            EffectBoundaryAction::Allow,
            "plan forbidden path '{bad_forbid}' must block src/export/invoices.rs"
        );
    }

    // Item 3b: Valid glob trajectory.repo_scope (["src/**"] or ["."]) MUST admit src/export/invoices.rs!
    for valid_scope in ["src/**", "."] {
        let t = fixture();
        let r = t.path();
        let aid = approval_fixture(r, RESUME_OPERATION, "global", &future);
        let mut traj = trajectory::load_trajectory(r, "run_execution").unwrap();
        traj.repo_scope = vec![valid_scope.into()];
        trajectory::write_trajectory(r, &traj).unwrap();
        checkpoint_execution(r, "run_execution", "cp_glob", std::slice::from_ref(&aid)).unwrap();
        let real_actor = crate::current_agent_id();
        let req = EffectBoundaryRequest {
            actor: real_actor.clone(),
            requested_action: "export.csv".into(),
            target_paths: BTreeSet::from(["src/export/invoices.rs".into()]),
            accepted_work: scope.clone(),
            current_policy_revision: "pol-v1".into(),
            live_grants: vec![grant_for(&real_actor)],
            required_holder: "export-holder".into(),
            now_epoch: 1000,
            minimum_inputs_present: true,
            minimum_inputs_fresh: true,
            policy_requires_independent_verdict: true,
            independent_verdict: ProofJudgment::Proven,
            record_state: EffectRecordState::Recorded,
        };
        let dec = evaluate_effect_boundary(r, "run_execution", "cp_glob", &req);
        assert_eq!(
            dec.action,
            EffectBoundaryAction::Allow,
            "valid trajectory repo_scope '{valid_scope}' must admit src/export/invoices.rs: {dec:?}"
        );
    }
}

#[test]
fn issue_2588_round4_regressions() {
    let future = "2099-01-01T00:00:00Z".to_string();
    let real_actor = crate::current_agent_id();

    let base_scope = |allowed: &[&str], forbidden: &[&str]| AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "owner-alice".into(),
        request_summary: "Export invoices".into(),
        constraints: vec![AcceptedConstraint {
            constraint_id: "c1".into(),
            allowed_actions: BTreeSet::from(["export.csv".into()]),
            allowed_paths: allowed.iter().map(|s| (*s).to_string()).collect(),
            forbidden_paths: forbidden.iter().map(|s| (*s).to_string()).collect(),
        }],
    };
    let grant_for = |permitted: &[&str]| LiveDelegationGrant {
        grant_id: "grant-1".into(),
        holder: "export-holder".into(),
        actor: real_actor.clone(),
        policy_revision: "pol-v1".into(),
        permitted_actions: BTreeSet::from(["export.csv".into()]),
        permitted_paths: permitted.iter().map(|s| (*s).to_string()).collect(),
        active: true,
        revoked: false,
        expires_at_epoch: Some(9_999_999),
    };

    // FA-1: Glob metacharacters in concrete target_paths must fail closed (NEVER Allow or bypass forbidden_paths).
    for meta_target in [
        "src/*",
        "src/**",
        "src/export/invoice?.rs",
        "src/export/[a].rs",
    ] {
        let scope = base_scope(&["src"], &["src/secrets"]);
        let grant = grant_for(&["src"]);
        assert!(
            !scope.covers_all_constraints("export.csv", &BTreeSet::from([meta_target.into()])),
            "FA-1: glob metacharacter target_path '{meta_target}' must fail closed in AcceptedConstraint::covers"
        );
        assert!(
            !grant.is_live_for(
                &real_actor,
                "pol-v1",
                "export.csv",
                &BTreeSet::from([meta_target.into()]),
                1000
            ),
            "FA-1: glob metacharacter target_path '{meta_target}' must fail closed in LiveDelegationGrant::is_live_for"
        );
    }

    // FA-2: Glob forbidden_paths in AcceptedConstraint must block matching concrete targets.
    let glob_forbid_scope = base_scope(&["src/**"], &["src/export/**"]);
    assert!(
        !glob_forbid_scope.covers_all_constraints(
            "export.csv",
            &BTreeSet::from(["src/export/invoices.rs".into()])
        ),
        "FA-2: AcceptedConstraint.forbidden_paths = 'src/export/**' must block src/export/invoices.rs"
    );

    // US-2: Glob allowed_paths & permitted_paths ('src/**') must admit concrete 'src/export/invoices.rs'.
    let glob_allow_scope = base_scope(&["src/**"], &["src/secrets/**"]);
    let glob_grant = grant_for(&["src/**"]);
    assert!(
        glob_allow_scope.covers_all_constraints(
            "export.csv",
            &BTreeSet::from(["src/export/invoices.rs".into()])
        ),
        "US-2: AcceptedConstraint.allowed_paths = 'src/**' must admit src/export/invoices.rs"
    );
    assert!(
        glob_grant.is_live_for(
            &real_actor,
            "pol-v1",
            "export.csv",
            &BTreeSet::from(["src/export/invoices.rs".into()]),
            1000
        ),
        "US-2: LiveDelegationGrant.permitted_paths = 'src/**' must admit src/export/invoices.rs"
    );

    // End-to-end check at evaluate_effect_boundary for US-2 and FA-1.
    let t = fixture();
    let r = t.path();
    let aid = approval_fixture(r, RESUME_OPERATION, "global", &future);
    let mut traj = trajectory::load_trajectory(r, "run_execution").unwrap();
    traj.repo_scope = vec!["src/**".into()];
    trajectory::write_trajectory(r, &traj).unwrap();
    checkpoint_execution(r, "run_execution", "cp_r4", std::slice::from_ref(&aid)).unwrap();

    let ok_req = EffectBoundaryRequest {
        actor: real_actor.clone(),
        requested_action: "export.csv".into(),
        target_paths: BTreeSet::from(["src/export/invoices.rs".into()]),
        accepted_work: glob_allow_scope.clone(),
        current_policy_revision: "pol-v1".into(),
        live_grants: vec![glob_grant.clone()],
        required_holder: "export-holder".into(),
        now_epoch: 1000,
        minimum_inputs_present: true,
        minimum_inputs_fresh: true,
        policy_requires_independent_verdict: true,
        independent_verdict: crate::core::governed_transition::ProofJudgment::Proven,
        record_state: EffectRecordState::Recorded,
    };
    assert_eq!(
        evaluate_effect_boundary(r, "run_execution", "cp_r4", &ok_req).action,
        EffectBoundaryAction::Allow
    );

    // Companion polish 6b: adopt_scope_edit rejects empty constraints and validates glob patterns cleanly.
    let empty_constraints_scope = AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "owner-alice".into(),
        request_summary: "Empty constraints".into(),
        constraints: vec![],
    };
    let edit_prop = ScopeEditProposal {
        proposal_id: "prop-r4-1".into(),
        proposed_by: "agent-a".into(),
        base_scope_revision: "scope-v1".into(),
        new_scope_revision: "scope-v2".into(),
        added_actions: BTreeSet::new(),
        added_paths: BTreeSet::from(["src/export/**".into()]),
        removed_forbidden_paths: BTreeSet::from(["src/export/**".into()]),
        affected_check_ids: vec!["chk-1".into()],
    };
    assert!(
        adopt_scope_edit(&empty_constraints_scope, &edit_prop, "owner-alice").is_err(),
        "adopt_scope_edit must reject scope with empty constraints"
    );
    let (adopted, _) = adopt_scope_edit(&glob_forbid_scope, &edit_prop, "owner-alice").expect(
        "adopt_scope_edit must support valid glob patterns in added_paths/removed_forbidden_paths",
    );
    assert!(
        adopted.covers_all_constraints(
            "export.csv",
            &BTreeSet::from(["src/export/invoices.rs".into()])
        ),
        "adopted removal of glob forbidden path 'src/export/**' must unblock src/export/invoices.rs"
    );

    // DOS-1: k=16 consecutive `**` segments must run in O(n*m) (< 250ms, not exponential backtracking).
    let evil_pat = format!("src/{}nonexistent.rs", "**/".repeat(16));
    let deep_target = "src/a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p/invoices.rs";
    let dos_scope = base_scope(&[&evil_pat], &[]);
    let started = std::time::Instant::now();
    let covered =
        dos_scope.covers_all_constraints("export.csv", &BTreeSet::from([deep_target.into()]));
    let elapsed = started.elapsed();
    assert!(!covered);
    assert!(
        elapsed.as_millis() < 250,
        "DOS-1: consecutive ** matching took {elapsed:?}, expected O(n*m) < 250ms"
    );
}

#[test]
fn normalize_governed_pattern_rejects_unsupported_posix_wildcards_2898() {
    // Supported concrete paths and `*`/`**` globs stay accepted.
    assert_eq!(
        normalize_governed_pattern("src/export/*.rs"),
        Some("src/export/*.rs".to_string())
    );
    assert_eq!(
        normalize_governed_pattern("src/**/*.rs"),
        Some("src/**/*.rs".to_string())
    );

    // Unsupported POSIX wildcard characters (`?`, `[`, `]`) must be rejected
    // for symmetry with `normalize_governed_path` rather than treated as literals.
    assert_eq!(
        normalize_governed_pattern("src/export/file?.rs"),
        None,
        "normalize_governed_pattern must reject '?'"
    );
    assert_eq!(
        normalize_governed_pattern("src/export/[ab].rs"),
        None,
        "normalize_governed_pattern must reject '[' and ']'"
    );
    assert_eq!(
        normalize_governed_pattern("src/export/a].rs"),
        None,
        "normalize_governed_pattern must reject unmatched ']'"
    );

    // Public scope evaluation must also fail closed when a constraint uses `?`/`[`/`]`.
    let bad_scope = AcceptedWorkScope {
        scope_revision: "scope-v1".into(),
        intent_owner: "owner-alice".into(),
        request_summary: "Reject unsupported POSIX wildcards".into(),
        constraints: vec![AcceptedConstraint {
            constraint_id: "c-posix".into(),
            allowed_actions: BTreeSet::from(["export.csv".into()]),
            allowed_paths: BTreeSet::from(["src/export/a?.rs".into()]),
            forbidden_paths: BTreeSet::new(),
        }],
    };
    assert!(
        !bad_scope
            .covers_all_constraints("export.csv", &BTreeSet::from(["src/export/a1.rs".into()]))
    );
    assert!(
        !bad_scope
            .covers_all_constraints("export.csv", &BTreeSet::from(["src/export/a?.rs".into()]))
    );
}
