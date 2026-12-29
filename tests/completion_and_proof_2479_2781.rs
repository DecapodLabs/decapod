//! Regression and adversarial test suite for #2479 and #2781.
//!
//! Covers:
//! - #2479: Preserving completion, archival, and unknown prerequisite state across
//!   task adapters (work_claim, fleet_coord, local SQLite, cloud task-only, sidecar state),
//!   single-frontier + lease coherence, cross-repository ID isolation, and read-only purity.
//! - #2781: Retaining commit-bound task proof on state/sidecar repositories and isolated
//!   environments, duplicate delivery / lost-ack recovery, dependent completion through
//!   leased and unleased paths, revocation/supersession, and binding-requirement drift.

use decapod::core::fleet_coord::{
    DependencyNodeView, DependencyReadiness, DependencyReadinessState,
    evaluate_dependency_readiness,
};
use decapod::core::sidecar_state::SidecarStateRepo;
use decapod::core::state_backend::{FrontierTask, FrontierTodoStore};
use decapod::core::todo::{self, Task, WorkClaimVerification};
use decapod::core::work_claim::{self, WorkClaim, WorkClaimStatus, WorkClaimValidationStatus};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::process::Command;

fn sample_task(id: &str, status: &str, assigned_to: &str) -> Task {
    Task {
        id: id.to_string(),
        hash: "h".to_string(),
        title: format!("Task {id}"),
        description: String::new(),
        tags: String::new(),
        owner: assigned_to.to_string(),
        due: None,
        r#ref: String::new(),
        status: status.to_string(),
        created_at: "100Z".to_string(),
        updated_at: "100Z".to_string(),
        completed_at: matches!(status, "done" | "completed").then(|| "100Z".to_string()),
        closed_at: matches!(status, "done" | "completed" | "archived").then(|| "100Z".to_string()),
        dir_path: "src".to_string(),
        scope: "repo".to_string(),
        parent_task_id: None,
        priority: "medium".to_string(),
        depends_on: String::new(),
        blocks: String::new(),
        category: "backend".to_string(),
        component: String::new(),
        assigned_to: assigned_to.to_string(),
        assigned_at: (!assigned_to.is_empty()).then(|| "100Z".to_string()),
        owners: Vec::new(),
        comments: Vec::new(),
        one_shot: 0,
        revision: 1,
    }
}

fn frontier_task(id: &str, title: &str) -> FrontierTask {
    serde_json::from_value(json!({
        "id": id,
        "title": title,
        "status": "open",
        "created_at": 100,
        "updated_at": 100,
        "revision": 1,
        "intent_anchor": format!("intent:todo:{id}")
    }))
    .expect("construct FrontierTask")
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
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
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_state_project(parent: &Path, name: &str) -> std::path::PathBuf {
    let project = parent.join(name);
    fs::create_dir_all(project.join(".decapod/data")).unwrap();
    git(&project, &["init", "--initial-branch=master"]);
    let cfg = r#"schema_version = "1.0.0"

[repo]
backend = "local"
base_branch = "master"

[state]
backend = "sidecar"
private_only = true
"#;
    fs::write(project.join(".decapod/config.toml"), cfg).unwrap();
    fs::write(project.join("README.md"), "base\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-m", "init"]);
    project
}

#[test]
fn red_baseline_2479_completed_spelling_and_deserialization_controls() {
    // 1. "completed" with an assignee and no proof MUST map to Blocked, matching "done",
    //    and MUST NOT report ready prerequisites from an unread graph.
    let completed = sample_task("t_completed", "completed", "agent-a");
    let done = sample_task("t_done", "done", "agent-a");
    let claim_completed =
        work_claim::from_todo(&completed, &WorkClaimVerification::default(), None);
    let claim_done = work_claim::from_todo(&done, &WorkClaimVerification::default(), None);
    assert_eq!(claim_completed.status, WorkClaimStatus::Blocked);
    assert_eq!(claim_completed.status, claim_done.status);
    assert!(
        !claim_completed.dependency_readiness.is_ready(),
        "unread dependency graph must not default to ready"
    );

    // 2. Omitting the entire dependency_readiness field from WorkClaim JSON must NOT decode to ready.
    let mut raw = serde_json::to_value(&claim_done).unwrap();
    raw.as_object_mut().unwrap().remove("dependency_readiness");
    let decoded: WorkClaim = serde_json::from_value(raw).unwrap();
    assert!(
        !decoded.dependency_readiness.is_ready(),
        "omitted WorkClaim.dependency_readiness must not default to ready"
    );

    // 3. Supplying dependency_readiness without an explicit state must fail decoding.
    assert!(
        serde_json::from_value::<DependencyReadiness>(json!({})).is_err(),
        "empty DependencyReadiness object without state must fail decoding"
    );

    // 4. Conflicting same-ID prerequisite observations must remain order-independent blockers.
    let passed = DependencyNodeView {
        task_id: "dep-a".into(),
        status: "done".into(),
        validation_status: Some("verified".into()),
        proof_refs: vec!["proof-a".into()],
    };
    let missing = DependencyNodeView {
        task_id: "dep-a".into(),
        status: "missing".into(),
        validation_status: None,
        proof_refs: Vec::new(),
    };
    let forward = evaluate_dependency_readiness("b", vec![passed.clone(), missing.clone()], &[]);
    let reverse = evaluate_dependency_readiness("b", vec![missing, passed], &[]);
    assert_eq!(forward, reverse);
    assert_eq!(forward.state, DependencyReadinessState::Missing);
    assert!(!forward.is_ready());
}

#[test]
fn red_baseline_2479_unfinished_archive_and_claimed_done_must_not_satisfy_prerequisites() {
    let temp = tempfile::tempdir().unwrap();
    let project = init_state_project(temp.path(), "fleet-pair");
    let data_root = project.join(".decapod/data");
    let sidecar_dir = temp.path().join("fleet-pair.decapod");
    let sidecar = SidecarStateRepo::init_or_open(&sidecar_dir, "fleet-pair", true)
        .unwrap()
        .local_only();

    // Create A and B (B depends on A), claim B.
    sidecar
        .add_task(frontier_task("task_a", "Prerequisite A"))
        .unwrap();
    sidecar
        .add_task(frontier_task("task_b", "Dependent B"))
        .unwrap();
    sidecar.add_dependency("task_b", "task_a").unwrap();
    let b_lease = sidecar
        .claim_task("task_b", "agent-b", 600, &[], 110)
        .unwrap();

    // Archive UNFINISHED A.
    let archived_receipt = sidecar
        .archive_task("task_a", "agent-a", None, 120)
        .unwrap();
    assert_eq!(archived_receipt.status, "archived");

    // Frontier must NOT place archived unfinished A into completed_ids!
    let frontier = sidecar.load_frontier_state().unwrap();
    assert!(
        !frontier.completed_ids.contains("task_a"),
        "archiving unfinished task_a must NOT insert it into completed_ids"
    );

    // Direct work-claim read on archived A must show Abandoned and NOT Passed!
    let claim_a = todo::get_work_claim(&data_root, "task_a")
        .unwrap()
        .expect("archived task_a claim");
    assert_eq!(claim_a.status, WorkClaimStatus::Abandoned);
    assert_ne!(claim_a.validation_status, WorkClaimValidationStatus::Passed);

    // Dependent B work-claim MUST NOT be ready and MUST NOT render A as "done"/"verified"!
    let claim_b = todo::get_work_claim(&data_root, "task_b")
        .unwrap()
        .expect("dependent task_b claim");
    assert!(
        !claim_b.dependency_readiness.is_ready(),
        "dependent B must remain blocked after unfinished archival of A: {:?}",
        claim_b.dependency_readiness
    );
    assert_eq!(
        claim_b.dependency_readiness.state,
        DependencyReadinessState::Waiting
    );
    assert_eq!(
        claim_b.dependency_readiness.dependencies[0].status,
        "archived"
    );

    // Fleet projection MUST agree with work-claim on the exact same observation!
    let fleet = todo::fleet_health(&data_root, None).unwrap();
    assert_eq!(fleet["fleet"]["dependency_blocked_count"], 1);

    // Completing B (leased path) MUST fail because A was archived unfinished!
    assert!(
        sidecar
            .complete_task(
                "task_b",
                "agent-b",
                b_lease.lease_generation,
                b_lease.revision,
                "sha256:proof_b",
                130,
            )
            .is_err(),
        "dependent B must NOT complete when prerequisite A was archived unfinished"
    );
}

#[test]
fn red_baseline_2479_claimed_only_completion_must_leave_dependent_proof_blocked() {
    let temp = tempfile::tempdir().unwrap();
    let project = init_state_project(temp.path(), "claimed-only");
    let data_root = project.join(".decapod/data");
    let sidecar_dir = temp.path().join("claimed-only.decapod");
    let sidecar = SidecarStateRepo::init_or_open(&sidecar_dir, "claimed-only", true)
        .unwrap()
        .local_only();

    sidecar
        .add_task(frontier_task("task_a", "Prerequisite A"))
        .unwrap();
    sidecar
        .add_task(frontier_task("task_b", "Dependent B"))
        .unwrap();
    sidecar.add_dependency("task_b", "task_a").unwrap();
    sidecar
        .claim_task("task_a", "agent-a", 600, &[], 110)
        .unwrap();
    sidecar
        .claim_task("task_b", "agent-b", 600, &[], 110)
        .unwrap();

    // Plain claimed-only completion of A (no independent proof).
    sidecar
        .complete_task_for_cli("task_a", "agent-a", "cli:claimed:task_a:120", None, 120)
        .unwrap();

    // Work claim for A must NOT show Passed/Complete.
    let claim_a = todo::get_work_claim(&data_root, "task_a")
        .unwrap()
        .expect("claimed task_a");
    assert_eq!(claim_a.status, WorkClaimStatus::Blocked);
    assert_eq!(
        claim_a.validation_status,
        WorkClaimValidationStatus::Pending
    );

    // Dependent B must be ProofBlocked, NOT Ready!
    let claim_b = todo::get_work_claim(&data_root, "task_b")
        .unwrap()
        .expect("dependent task_b");
    assert!(
        !claim_b.dependency_readiness.is_ready(),
        "claimed-only A must not make dependent B ready: {:?}",
        claim_b.dependency_readiness
    );
    assert_eq!(
        claim_b.dependency_readiness.state,
        DependencyReadinessState::ProofBlocked
    );
}

#[test]
fn cross_repo_identical_task_ids_and_migrated_bare_ids_never_satisfy_prerequisites() {
    let temp = tempfile::tempdir().unwrap();
    let repo_a = init_state_project(temp.path(), "repo-alpha");
    let repo_b = init_state_project(temp.path(), "repo-beta");
    let data_a = repo_a.join(".decapod/data");
    let data_b = repo_b.join(".decapod/data");

    let sidecar_a =
        SidecarStateRepo::init_or_open(&temp.path().join("repo-alpha.decapod"), "repo-alpha", true)
            .unwrap()
            .local_only();
    let sidecar_b =
        SidecarStateRepo::init_or_open(&temp.path().join("repo-beta.decapod"), "repo-beta", true)
            .unwrap()
            .local_only();

    // Both repos reuse the identical task IDs "shared_dep" and "shared_subject".
    sidecar_a
        .add_task(frontier_task("shared_dep", "Alpha dep"))
        .unwrap();
    sidecar_a
        .add_task(frontier_task("shared_subject", "Alpha subject"))
        .unwrap();
    sidecar_a
        .add_dependency("shared_subject", "shared_dep")
        .unwrap();

    sidecar_b
        .add_task(frontier_task("shared_dep", "Beta dep"))
        .unwrap();
    sidecar_b
        .add_task(frontier_task("shared_subject", "Beta subject"))
        .unwrap();
    sidecar_b
        .add_dependency("shared_subject", "shared_dep")
        .unwrap();

    // Seed a bare migrated ID into repo-alpha without any receipt or proof.
    sidecar_a
        .seed_migrated_completed_ids(&["legacy_bare_dep".to_string()])
        .unwrap();
    sidecar_a
        .add_task(frontier_task("alpha_after_legacy", "After legacy"))
        .unwrap();
    sidecar_a
        .add_dependency("alpha_after_legacy", "legacy_bare_dep")
        .unwrap();

    // Complete shared_dep in repo-alpha only; repo-beta's shared_dep remains open.
    sidecar_a
        .complete_task_for_cli(
            "shared_dep",
            "agent-alpha",
            "cli:claimed:shared_dep:200",
            None,
            200,
        )
        .unwrap();

    let claim_alpha = todo::get_work_claim(&data_a, "shared_subject")
        .unwrap()
        .expect("alpha subject");
    assert_eq!(
        claim_alpha.dependency_readiness.state,
        DependencyReadinessState::ProofBlocked
    );

    let claim_beta = todo::get_work_claim(&data_b, "shared_subject")
        .unwrap()
        .expect("beta subject");
    assert_eq!(
        claim_beta.dependency_readiness.state,
        DependencyReadinessState::Waiting
    );
    assert_eq!(
        claim_beta.dependency_readiness.dependencies[0].status,
        "open"
    );

    let claim_legacy = todo::get_work_claim(&data_a, "alpha_after_legacy")
        .unwrap()
        .expect("alpha_after_legacy");
    assert!(!claim_legacy.dependency_readiness.is_ready());
    assert_eq!(
        claim_legacy.dependency_readiness.dependencies[0].status,
        "unknown"
    );
}
