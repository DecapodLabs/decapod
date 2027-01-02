// Moved from src/decapod/core/validate.rs
use super::{
    SurfaceKind, VALIDATION_RECEIPT_PATH, ValidationContext, advisory, fail,
    governance_paths_updated_vs_base, is_allowed_non_code_path, is_decapod_isolated_worktree,
    is_non_code_path, note, pass, predict_ci_outcome, receipt_is_reusable, skip, strip_git_quotes,
    validate_control_plane_contract, validate_git_workspace_context,
    validate_publication_bundle_currency, validate_root_dockerfile_seed_detection,
    validate_spec_drift, validate_watcher_audit, warn,
};
use super::{is_protected_git_branch, parse_ahead_behind_counts};
use crate::core::events;
use crate::core::store::{Store, StoreKind};
use crate::core::{research_claims, trajectory};
use crate::plan_governance::{self, GovernedPlan, PlanState, ScopeConstraints};
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use tempfile::tempdir;

#[test]
fn validation_reports_current_recorded_instruction_for_legacy_approval() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let store = Store {
        kind: StoreKind::Repo,
        root: root.join(".decapod/data"),
    };
    let mut plan = plan_governance::init_plan(
        root,
        plan_governance::InitPlanInput {
            title: "Compatibility".into(),
            intent: "Preserve API v1".into(),
            todo_ids: vec!["missing-task".into()],
            proof_hooks: vec![],
            unknowns: vec![],
            human_questions: vec![],
            stop_conditions: vec![],
            unresolved_contradictions: vec!["Later request removes API v1".into()],
            deferred_questions: vec![],
            constraints: ScopeConstraints::default(),
            phases: vec![],
        },
    )
    .unwrap();
    plan.state = PlanState::Approved;
    plan_governance::save_plan(root, &plan).unwrap();

    let context = ValidationContext::new();
    super::validate_plan_governed_execution_gate(&store, &context, root).unwrap();
    let failures = context.fails.lock().unwrap();
    let failure = failures
        .iter()
        .find(|failure| failure.contains("NEEDS_HUMAN_INPUT"))
        .unwrap_or_else(|| panic!("missing recorded contradiction in {failures:?}"));
    let payload: serde_json::Value =
        serde_json::from_str(failure.split_once("payload=").unwrap().1).unwrap();
    assert_eq!(
        payload["instruction_readiness"],
        serde_json::to_value(
            plan_governance::instruction_readiness_at(
                root,
                &plan,
                crate::core::validation_rules::EvaluationPhase::Validation,
            )
            .unwrap(),
        )
        .unwrap()
    );
}

#[test]
fn branch_file_validation_dispatch_uses_working_root() {
    // Check the dispatcher as well as each gate's behavior below: a gate can
    // work correctly in isolation while its caller supplies the host store root.
    let source = include_str!("../../../src/decapod/core/validate.rs");
    let dispatch = source.split("pub fn run_validation(").nth(1).unwrap();
    for call in [
        "validate_docs_templates_bucket(ctx, working_root)",
        "validate_interface_contract_bootstrap(ctx, working_root)",
        "validate_health_purity(ctx, working_root)",
        "validate_project_scoped_state(store, ctx, working_root)",
        "validate_recursive_improvement_passes_if_present(ctx, working_root)",
        "validate_internalization_artifacts_if_present(ctx, working_root)",
    ] {
        assert!(
            dispatch.contains(call),
            "branch-file gate lost its workspace binding: {call}"
        );
        assert!(!dispatch.contains(&call.replace("working_root", "main_root")));
    }
}

#[test]
fn branch_entrypoint_and_interface_gates_do_not_require_host_source_files() {
    let host = tempdir().unwrap();
    let branch = tempdir().unwrap();
    fs::create_dir_all(host.path().join(".decapod/data")).unwrap();
    fs::create_dir_all(branch.path().join(".decapod")).unwrap();
    for name in [
        "AGENTS.md",
        "CLAUDE.md",
        "GEMINI.md",
        "CODEX.md",
        ".decapod/README.md",
    ] {
        fs::write(branch.path().join(name), "Branch-owned entrypoint\n").unwrap();
    }
    fs::create_dir_all(branch.path().join("assets")).unwrap();
    fs::write(branch.path().join("assets/constitution.json"), "{}").unwrap();

    let host_ctx = ValidationContext::new();
    super::validate_docs_templates_bucket(&host_ctx, host.path()).unwrap();
    assert_eq!(host_ctx.fail_count.load(Ordering::Relaxed), 5);
    let branch_ctx = ValidationContext::new();
    super::validate_docs_templates_bucket(&branch_ctx, branch.path()).unwrap();
    assert_eq!(branch_ctx.fail_count.load(Ordering::Relaxed), 0);

    let host_ctx = ValidationContext::new();
    super::validate_interface_contract_bootstrap(&host_ctx, host.path()).unwrap();
    assert_eq!(host_ctx.skip_count.load(Ordering::Relaxed), 1);
    let branch_ctx = ValidationContext::new();
    super::validate_interface_contract_bootstrap(&branch_ctx, branch.path()).unwrap();
    assert!(branch_ctx.pass_count.load(Ordering::Relaxed) > 0);
    assert_eq!(branch_ctx.skip_count.load(Ordering::Relaxed), 0);
}

#[test]
fn branch_health_and_state_violations_cannot_hide_behind_clean_host() {
    let host = tempdir().unwrap();
    let branch = tempdir().unwrap();
    fs::create_dir_all(host.path().join(".decapod/data")).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: host.path().join(".decapod/data"),
    };
    fs::write(branch.path().join("README.md"), "(health: VERIFIED)\n").unwrap();
    fs::write(branch.path().join("misplaced.db"), "branch state").unwrap();
    let host_ctx = ValidationContext::new();
    super::validate_health_purity(&host_ctx, host.path()).unwrap();
    super::validate_project_scoped_state(&store, &host_ctx, host.path()).unwrap();
    assert_eq!(host_ctx.fail_count.load(Ordering::Relaxed), 0);
    let branch_ctx = ValidationContext::new();
    super::validate_health_purity(&branch_ctx, branch.path()).unwrap();
    super::validate_project_scoped_state(&store, &branch_ctx, branch.path()).unwrap();
    assert_eq!(branch_ctx.fail_count.load(Ordering::Relaxed), 2);
}

#[test]
fn branch_recursive_and_internalization_evidence_is_not_skipped_with_host_absence() {
    let host = tempdir().unwrap();
    let branch = tempdir().unwrap();
    fs::create_dir_all(
        branch
            .path()
            .join(".decapod/managed/artifacts/internalizations/current"),
    )
    .unwrap();
    fs::write(
        branch.path().join(".decapod/governance.json"),
        "malformed branch evidence",
    )
    .unwrap();
    let host_ctx = ValidationContext::new();
    super::validate_recursive_improvement_passes_if_present(&host_ctx, host.path()).unwrap();
    super::validate_internalization_artifacts_if_present(&host_ctx, host.path()).unwrap();
    assert_eq!(host_ctx.fail_count.load(Ordering::Relaxed), 0);
    let branch_ctx = ValidationContext::new();
    assert!(
        super::validate_recursive_improvement_passes_if_present(&branch_ctx, branch.path())
            .is_err()
    );
    super::validate_internalization_artifacts_if_present(&branch_ctx, branch.path()).unwrap();
    assert_eq!(branch_ctx.fail_count.load(Ordering::Relaxed), 1);
}

fn git_init(dir: &std::path::Path) {
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(dir)
        .output()
        .expect("git init");
    std::process::Command::new("git")
        .args(["config", "user.email", "test@test.com"])
        .current_dir(dir)
        .output()
        .expect("git config email");
    std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(dir)
        .output()
        .expect("git config name");
}

fn git_commit(dir: &std::path::Path, msg: &str) {
    fs::write(dir.join(".gitkeep"), "").expect("write gitkeep");
    std::process::Command::new("git")
        .args(["add", "-A"])
        .current_dir(dir)
        .output()
        .expect("git add");
    std::process::Command::new("git")
        .args(["commit", "-m", msg])
        .current_dir(dir)
        .output()
        .expect("git commit");
}

#[test]
fn watcher_audit_gate_observes_canonical_sqlite_event() {
    let dir = tempdir().expect("tempdir");
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    events::append(
        &store.root,
        events::WATCHER,
        &serde_json::json!({
            "event_id": "watcher-validation",
            "ts": "1785620000Z",
            "event_type": "watcher.run",
            "actor": "watcher"
        }),
    )
    .expect("append canonical watcher event");
    let ctx = ValidationContext::new();
    validate_watcher_audit(&store, &ctx, false).expect("watcher audit gate");
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    assert!(!dir.path().join("watcher.events.jsonl").exists());
}

#[test]
fn healthy_spec_drift_gate_emits_no_warning() {
    let dir = tempdir().expect("tempdir");
    let specs = dir.path().join(".decapod/managed/specs");
    fs::create_dir_all(&specs).expect("create specs");
    for (name, body) in [
        (
            "INTERFACES.md",
            "# Interfaces\n## Inbound Contracts\n## Data Ownership\n",
        ),
        (
            "SEMANTICS.md",
            "# Semantics\n## State Machines\n## Invariants\n",
        ),
        (
            "OPERATIONS.md",
            "# Operations\n## Service Level Objectives\n## Monitoring\n## Incident Response\n",
        ),
        (
            "SECURITY.md",
            "# Security\n## Threat Model\n## Authentication\n## Authorization\n## Data Classification\n",
        ),
    ] {
        fs::write(specs.join(name), body).expect("write healthy spec");
    }

    let ctx = ValidationContext::new();
    validate_spec_drift(&ctx, dir.path()).expect("spec drift gate");
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
}

#[test]
fn empty_task_projection_does_not_claim_missing_canonical_evidence() {
    let dir = tempdir().expect("tempdir");
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    events::append(
        &store.root,
        events::BROKER,
        &serde_json::json!({
            "event_id": "broker-validation",
            "ts": "1785620000Z",
            "event_type": "broker.request",
            "actor": "test"
        }),
    )
    .expect("append canonical broker event");
    let db_path = store.root.join(crate::core::schemas::LOCAL_DB_NAME);
    let conn = crate::core::db::db_connect(&db_path.to_string_lossy()).expect("open store");
    conn.execute_batch("CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY)")
        .expect("create empty task projection");

    let ctx = ValidationContext::new();
    validate_control_plane_contract(&store, &ctx, false).expect("control plane gate");
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
}

#[test]
fn test_validate_root_dockerfile_seed_detection() {
    let tmp = tempdir().expect("temporary repository");
    fs::write(
            tmp.path().join("Dockerfile"),
            "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.72.13\nFROM $DECAPOD_IMAGE\nLABEL org.decapod.managed=\"workspace\"\n",
        )
        .expect("write root Dockerfile");

    let ctx = ValidationContext::new();
    validate_root_dockerfile_seed_detection(&ctx, tmp.path())
        .expect("root Dockerfile validation should complete");

    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert!(ctx.fails.lock().unwrap().iter().any(|failure| {
        failure.contains("Root Dockerfile contains Decapod workspace image markers")
    }));
}

fn decapod_worktree_fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let tmp = tempdir().expect("tempdir");
    let main_root = tmp.path().join("main");
    fs::create_dir_all(&main_root).expect("create main");
    git_init(&main_root);
    git_commit(&main_root, "init");

    let wt_path = main_root
        .join(".decapod")
        .join("workspaces")
        .join("agent-test-task");
    fs::create_dir_all(wt_path.parent().unwrap()).expect("create workspaces dir");
    let output = std::process::Command::new("git")
        .args([
            "worktree",
            "add",
            "-b",
            "agent/test/task",
            wt_path.to_str().unwrap(),
        ])
        .current_dir(&main_root)
        .output()
        .expect("git worktree add");
    assert!(
        output.status.success(),
        "git worktree add failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    (tmp, main_root, wt_path)
}

#[test]
fn protected_branch_matching_is_limited_to_protected_refs() {
    assert!(is_protected_git_branch("master"));
    assert!(is_protected_git_branch("main"));
    assert!(is_protected_git_branch("release/2026.05"));
    assert!(!is_protected_git_branch("agent/codex/fix"));
    assert!(!is_protected_git_branch("feature/main-cleanup"));
}

#[test]
fn parses_git_ahead_behind_counts() {
    assert_eq!(parse_ahead_behind_counts("3\t1\n"), Some((3, 1)));
    assert_eq!(parse_ahead_behind_counts("0 12"), Some((0, 12)));
    assert_eq!(parse_ahead_behind_counts("bad 12"), None);
}

#[test]
fn ci_prediction_preserves_actionable_validation_signals() {
    let failures = vec!["gate failed".to_string()];
    let warnings = vec!["review this warning".to_string()];

    let failed = predict_ci_outcome(1, 1, &failures, &warnings);
    assert_eq!(failed.result, "fail");
    assert_eq!(failed.confidence, "high");
    assert_eq!(failed.reasons, failures);
    assert!(!failed.recommendations.is_empty());

    let review = predict_ci_outcome(0, 1, &[], &warnings);
    assert_eq!(review.result, "review");
    assert_eq!(review.confidence, "medium");
    assert_eq!(review.reasons, warnings);

    let passing = predict_ci_outcome(0, 0, &[], &[]);
    assert_eq!(passing.result, "pass");
    assert_eq!(passing.confidence, "high");
}

#[test]
fn unbound_worktree_is_not_admitted_for_validation_by_path_alone() {
    let (_tmp, main_root, wt_path) = decapod_worktree_fixture();

    // A linked Git worktree at a managed path is insufficient by itself:
    // authoring requires the current task lease and a verified checkout binding.
    assert!(crate::workspace::is_canonical_decapod_workspace_path(
        &wt_path
    ));
    assert!(!is_decapod_isolated_worktree(&main_root, &wt_path));
    assert!(
        !is_decapod_isolated_worktree(&wt_path, &wt_path),
        "a different main_root argument must never grant unbound checkout authority"
    );
}

#[test]
fn issue_757_workspace_status_and_validate_agree_on_unbound_worktree() {
    let (_tmp, _main_root, wt_path) = decapod_worktree_fixture();
    let ctx = ValidationContext::new();

    let status = crate::workspace::get_workspace_status(&wt_path)
        .expect("workspace status should resolve the isolated worktree");
    assert!(status.git.in_worktree);
    assert!(!status.git.is_main_repo);
    assert!(!status.can_work, "unbound worktree must fail closed");

    validate_git_workspace_context(&ctx, &wt_path, &wt_path).expect("workspace context validation");

    assert!(
        ctx.fail_count.load(Ordering::Relaxed) > 0,
        "workspace validation must agree with authoring custody admission"
    );
    let failures = ctx.fails.lock().unwrap();
    assert!(!status.blockers.is_empty());
    for blocker in &status.blockers {
        assert!(failures.iter().any(|failure| {
            failure.contains(&blocker.message) && failure.contains(&blocker.resolve_hint)
        }));
    }
    assert!(
        failures
            .iter()
            .all(|failure| !failure.contains("workspace_context_mismatch"))
    );
}

#[test]
fn external_worktree_reports_context_mismatch_instead_of_generic_failure() {
    let (_tmp, main_root, _decapod_path) = decapod_worktree_fixture();
    let external_path = main_root
        .parent()
        .expect("fixture parent")
        .join("external-worktree");
    let output = std::process::Command::new("git")
        .args([
            "worktree",
            "add",
            "-b",
            "external/agent",
            external_path.to_str().unwrap(),
        ])
        .current_dir(&main_root)
        .output()
        .expect("external worktree should start");
    assert!(output.status.success());

    let ctx = ValidationContext::new();
    validate_git_workspace_context(&ctx, &main_root, &external_path)
        .expect("workspace context validation");
    let failures = ctx.fails.lock().unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert!(failures.iter().any(|failure| {
        failure.contains("workspace_context_mismatch") && failure.contains("not Decapod-owned")
    }));
}

// --- is_allowed_non_code_path ---

#[test]
fn non_code_allows_docs_directory() {
    assert!(is_allowed_non_code_path("docs/agent/api-index.md"));
    assert!(is_allowed_non_code_path("docs/sub/deep/file.txt"));
    assert!(!is_allowed_non_code_path("src/main.rs"));
}

#[test]
fn non_code_allows_markdown_anywhere() {
    // .md extension is always allowed regardless of directory
    assert!(is_allowed_non_code_path("README.md"));
    assert!(is_allowed_non_code_path("docs/guide.md"));
    assert!(is_allowed_non_code_path("sub/dir/notes.md"));
    assert!(is_allowed_non_code_path("src/lib.md"));
    assert!(!is_allowed_non_code_path("src/lib.rs"));
}

#[test]
fn non_code_allows_decapod_config_and_override() {
    assert!(is_allowed_non_code_path(".decapod/config.toml"));
    assert!(is_allowed_non_code_path(".decapod/OVERRIDE.md"));
    assert!(!is_allowed_non_code_path(".decapod/other.toml"));
    assert!(!is_allowed_non_code_path(".decapod/data/store.jsonl"));
}

#[test]
fn non_code_allows_generated_specs_and_artifacts() {
    assert!(is_allowed_non_code_path(".decapod/managed/specs/INTENT.md"));
    assert!(is_allowed_non_code_path(
        ".decapod/managed/artifacts/plan.json"
    ));
    assert!(is_allowed_non_code_path(
        ".decapod/managed/specs/deep/nested.md"
    ));
    // .md files always pass via the ends_with(".md") rule, so this is allowed too
    assert!(is_allowed_non_code_path(".decapod/managed/other.md"));
    // A non-.md file in generated/ but outside specs/ or artifacts/ is rejected
    assert!(!is_allowed_non_code_path(".decapod/managed/other.json"));
}

#[test]
fn non_code_allows_contracts() {
    assert!(is_allowed_non_code_path(".decapod/contracts/interface.md"));
    assert!(!is_allowed_non_code_path(".decapod/contracts")); // no trailing slash/file
}

#[test]
fn non_code_rejects_source_files() {
    assert!(!is_allowed_non_code_path("src/lib.rs"));
    assert!(!is_allowed_non_code_path("lib/python/main.py"));
    assert!(!is_allowed_non_code_path("package.json"));
    assert!(!is_allowed_non_code_path("Cargo.toml"));
}

// --- is_non_code_path (porcelain line parsing) ---

#[test]
fn non_code_path_ordinary_modified() {
    assert!(is_non_code_path(" M docs/guide.md"));
    assert!(is_non_code_path("M  .decapod/config.toml"));
    assert!(!is_non_code_path(" M src/main.rs"));
}

#[test]
fn non_code_path_short_line_rejected() {
    assert!(!is_non_code_path(" M ")); // too short
    assert!(!is_non_code_path(""));
}

#[test]
fn non_code_path_rename_both_sides_must_qualify() {
    assert!(is_non_code_path("R  docs/old.md -> docs/new.md"));
    assert!(!is_non_code_path("R  docs/old.md -> src/new.rs"));
    assert!(!is_non_code_path("R  src/old.rs -> docs/new.md"));
}

#[test]
fn non_code_path_copy_both_sides_must_qualify() {
    assert!(is_non_code_path("C  docs/template.md -> docs/copy.md"));
    assert!(!is_non_code_path("C  docs/template.md -> src/copy.rs"));
}

// --- strip_git_quotes ---

#[test]
fn strip_quotes_removes_surrounding_double_quotes() {
    assert_eq!(strip_git_quotes("\"weird file.md\""), "weird file.md");
    assert_eq!(strip_git_quotes("normal.md"), "normal.md");
    assert_eq!(strip_git_quotes("\"\""), "");
}

#[test]
fn non_code_path_quoted_filename() {
    assert!(is_non_code_path(" M \"weird name.md\""));
    assert!(!is_non_code_path(" M \"weird name.rs\""));
}

#[test]
fn surface_kind_variants_are_correct() {
    assert_eq!(SurfaceKind::Authority, SurfaceKind::Authority);
    assert_eq!(SurfaceKind::Evidence, SurfaceKind::Evidence);
    assert_eq!(SurfaceKind::Projection, SurfaceKind::Projection);
    assert_ne!(SurfaceKind::Authority, SurfaceKind::Projection);
    assert_ne!(SurfaceKind::Evidence, SurfaceKind::Projection);
}

#[test]
fn surface_kind_serialization() {
    use serde_json::json;
    let authority = json!(SurfaceKind::Authority);
    let evidence = json!(SurfaceKind::Evidence);
    let projection = json!(SurfaceKind::Projection);
    assert_eq!(authority, "Authority");
    assert_eq!(evidence, "Evidence");
    assert_eq!(projection, "Projection");
}

#[test]
fn typed_result_vocabulary_clean_run_has_zero_warn() {
    let ctx = ValidationContext::new();
    pass("clean pass", &ctx);
    note("methodology note only", &ctx);
    advisory("non-blocking advisory", &ctx);
    skip("optional surface absent", &ctx);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.note_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.advisory_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
}

#[test]
fn typed_result_vocabulary_advisory_and_note_do_not_mutate_warnings() {
    let ctx = ValidationContext::new();
    note("informational methodology", &ctx);
    advisory("review recommended", &ctx);
    note("another note", &ctx);
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 0);
    assert!(ctx.warns.lock().unwrap().is_empty());
    assert_eq!(ctx.note_count.load(Ordering::Relaxed), 2);
    assert_eq!(ctx.advisory_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.notes.lock().unwrap().len(), 2);
    assert_eq!(ctx.advisories.lock().unwrap().len(), 1);
}

#[test]
fn typed_result_vocabulary_condition_warning_and_blocking_failure() {
    let ctx = ValidationContext::new();
    warn("condition-specific warning", &ctx);
    fail("blocking finding", &ctx);
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(
        ctx.warns.lock().unwrap().clone(),
        vec!["condition-specific warning".to_string()]
    );
    assert_eq!(
        ctx.fails.lock().unwrap().clone(),
        vec!["blocking finding".to_string()]
    );
    // notes/advisories stay orthogonal
    assert_eq!(ctx.note_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.advisory_count.load(Ordering::Relaxed), 0);
}

#[test]
fn typed_result_vocabulary_skip_is_not_pass() {
    let ctx = ValidationContext::new();
    skip("skipped gate", &ctx);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.warn_count.load(Ordering::Relaxed), 0);
}

#[test]
fn skip_fingerprint_gates_requires_truthy_value() {
    // Empty string is what GitHub Actions emits for `false && '1' || ''`.
    // Presence alone must not bypass fingerprint enforcement on PRs.
    unsafe {
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES");
    }
    assert!(!super::skip_fingerprint_gates());

    unsafe {
        std::env::set_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES", "");
    }
    assert!(!super::skip_fingerprint_gates());

    unsafe {
        std::env::set_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES", "0");
    }
    assert!(!super::skip_fingerprint_gates());

    unsafe {
        std::env::set_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES", "1");
    }
    assert!(super::skip_fingerprint_gates());

    unsafe {
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES");
    }
}

fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn seed_publication_bundle(dir: &Path) {
    for surface in ["AGENTS.md", "CLAUDE.md", "CODEX.md", "GEMINI.md"] {
        fs::write(
            dir.join(surface),
            format!(
                "<!-- decapod-release: {} -->\n<!-- decapod-fingerprint: deadbeef -->\n# {surface}\n",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .expect("entrypoint");
    }
    let docker = dir.join(".decapod/managed/Dockerfile.decapod");
    fs::create_dir_all(docker.parent().unwrap()).expect("managed");
    fs::write(
        &docker,
        format!(
            "# Generated by decapod container profile\nARG DECAPOD_VERSION={}\n",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .expect("dockerfile");
    let specs = dir.join(".decapod/managed/specs");
    fs::create_dir_all(&specs).expect("specs");
    fs::write(specs.join("INTENT.md"), "# Intent\n\nBase.\n").expect("intent");
    fs::write(dir.join(".decapod/managed/.manifest.json"), "{}\n").expect("manifest");

    research_claims::ensure_template(dir, false).expect("claims template");
    let plan = GovernedPlan {
        reflection: None,
        spec_reviews: Vec::new(),
        schema_version: "1.0.0".to_string(),
        title: "fixture".to_string(),
        intent: "fixture intent".to_string(),
        state: PlanState::Approved,
        accepted_selected_work_revision: None,
        todo_ids: vec!["test_01fixture".to_string()],
        proof_hooks: vec![],
        unknowns: vec![],
        human_questions: vec![],
        stop_conditions: vec![],
        unresolved_contradictions: vec![],
        deferred_questions: vec![],
        constraints: ScopeConstraints::default(),
        phases: vec![],
        updated_at: "1780000000Z".to_string(),
        original_request: None,
        clarifications: Vec::new(),
        derived_duties: Vec::new(),
        delivery_endpoint: None,
        delivery_phase: None,
        defect_dispositions: Vec::new(),
        accepted_user_outcome: None,
        candidate_interpretation: None,
        acceptance_criteria: Vec::new(),
    };
    plan_governance::save_plan(dir, &plan).expect("plan");
    trajectory::init_trajectory(
        dir,
        trajectory::TrajectoryInit {
            run_id: "run_fixture".to_string(),
            task_id: Some("test_01fixture".to_string()),
            intent_id: None,
            original_intent: "original".to_string(),
            derived_intent: "derived".to_string(),
            active_boundaries: vec!["b".to_string()],
            repo_scope: vec![".".to_string()],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .expect("trajectory");
    let receipt: super::ValidationReceipt = serde_json::from_str(
        r#"{
  "schema_version": "1.0.0",
  "kind": "validation_receipt",
  "decapod_release": "0.0.0",
  "git_revision": "deadbeef",
  "repo_signal_fingerprint": "0",
  "trajectory_run_id": null,
  "trajectory_artifact_hash": null,
  "validation_epoch": {
    "schema_version": "1.0.0",
    "epoch_id": "ve_test",
    "evaluator_identity": "test",
    "evaluator_set_hash": "sha256:00",
    "constitution_version": "test",
    "constitution_hash": "sha256:00",
    "validation_profile": "test",
    "validation_profile_hash": "sha256:00",
    "proof_rubric": "test",
    "proof_rubric_hash": "sha256:00",
    "generated_specs_manifest_hash": "sha256:00",
    "generated_specs_fingerprint": "0",
    "material_hashes": {}
  },
  "status": "ok",
  "pass_count": 0,
  "fail_count": 0,
  "warn_count": 0,
  "elapsed_ms": 0,
  "drift_findings": [],
  "temporary_artifacts_cleaned": 0,
  "receipt_hash": "sha256:00"
}
"#,
    )
    .unwrap();
    let receipt = receipt.with_recomputed_hash().unwrap();
    crate::core::governance_document::write_section(
        dir,
        "validation",
        &serde_json::to_value(receipt).unwrap(),
    )
    .unwrap();
}

/// A/B/G: inherited bundle at HEAD with only app commits must not fail this gate
/// for missing release-bound paths, and must not demand per-commit participation.
#[test]
fn publication_bundle_currency_accepts_inherited_bundle_without_diff_churn() {
    unsafe {
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_GIT_GATES");
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES");
    }
    let tmp = tempdir().expect("tmpdir");
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "t@t.com"]);
    git(dir, &["config", "user.name", "t"]);
    seed_publication_bundle(dir);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "base with full bundle"]);

    git(dir, &["checkout", "-b", "agent/test/currency"]);
    fs::write(dir.join("app.txt"), "feature\n").expect("app");
    fs::write(
        dir.join(".decapod/managed/specs/INTENT.md"),
        "# Intent\n\nBase.\n\n## Material rewrite for #1232\n",
    )
    .expect("material intent");
    // Do not touch entrypoints, Dockerfile, governance, or manifest.
    git(dir, &["add", "app.txt", ".decapod/managed/specs/INTENT.md"]);
    git(dir, &["commit", "-m", "app + material intent only"]);
    fs::write(dir.join("app2.txt"), "more\n").expect("app2");
    git(dir, &["add", "app2.txt"]);
    git(dir, &["commit", "-m", "incremental app commit"]);

    // Prove intermediate commits did not re-touch the release-bound bundle.
    let log = std::process::Command::new("git")
        .args(["log", "master..HEAD", "--name-only", "--pretty=format:"])
        .current_dir(dir)
        .output()
        .expect("git log");
    let names = String::from_utf8_lossy(&log.stdout);
    for forbidden in [
        "AGENTS.md",
        "CLAUDE.md",
        "CODEX.md",
        "GEMINI.md",
        ".decapod/managed/Dockerfile.decapod",
        crate::core::governance_document::GOVERNANCE_PATH,
    ] {
        assert!(
            !names.lines().any(|l| l.trim() == forbidden),
            "feature commits must not need {forbidden} churn; saw:\n{names}"
        );
    }

    let ctx = ValidationContext::new();
    validate_publication_bundle_currency(&ctx, dir).expect("gate runs");
    assert_eq!(
        ctx.fail_count.load(Ordering::Relaxed),
        0,
        "inherited loadable bundle at HEAD must pass currency gate without per-commit participation"
    );
    assert!(ctx.pass_count.load(Ordering::Relaxed) >= 1);
}

/// C: base release pin older than running binary and no release-bound refresh
/// on the branch ⇒ this gate fails (sibling integrity would also fail).
#[test]
fn publication_bundle_currency_fails_when_release_advanced_without_refresh() {
    unsafe {
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_GIT_GATES");
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES");
    }
    let tmp = tempdir().expect("tmpdir");
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "t@t.com"]);
    git(dir, &["config", "user.name", "t"]);
    seed_publication_bundle(dir);
    // Force base pin to a non-running release while leaving content otherwise intact.
    fs::write(
        dir.join("AGENTS.md"),
        "<!-- decapod-release: 0.0.0-stale -->\n<!-- decapod-fingerprint: deadbeef -->\n# AGENTS.md\n",
    )
    .expect("stale agents");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "base with stale release pin"]);

    git(dir, &["checkout", "-b", "agent/test/release-advance"]);
    fs::write(dir.join("only-app.txt"), "x\n").expect("app");
    git(dir, &["add", "only-app.txt"]);
    git(dir, &["commit", "-m", "app without release-bound refresh"]);

    let ctx = ValidationContext::new();
    validate_publication_bundle_currency(&ctx, dir).expect("gate runs");
    assert!(
        ctx.fail_count.load(Ordering::Relaxed) >= 1,
        "release advance without refreshing release-bound paths must fail"
    );
}

#[test]
fn scoped_source_currency_preserves_headers_without_waiving_other_bundle_checks() {
    for defect in [
        "none",
        "missing_config",
        "disabled",
        "fork",
        "multiple_pushes",
        "tamper",
        "missing_docker",
        "missing_manifest",
        "invalid_base_manifest",
    ] {
        let fixture = crate::core::entrypoint_integrity::development_source_fixture();
        let dir = fixture.path();
        seed_publication_bundle(dir);
        for surface in crate::core::entrypoint_integrity::ENTRYPOINT_FILES {
            fs::write(
                dir.join(surface),
                crate::core::entrypoint_integrity::render_entrypoint_for_release(
                    surface, "0.107.4",
                )
                .unwrap(),
            )
            .unwrap();
        }
        let manifest = dir.join(".decapod/managed/.manifest.json");
        fs::write(
            &manifest,
            serde_json::json!({"decapod_release": env!("CARGO_PKG_VERSION")}).to_string(),
        )
        .unwrap();
        match defect {
            "missing_config" => fs::remove_file(dir.join(".decapod/config.toml")).unwrap(),
            "disabled" => fs::write(
                dir.join(".decapod/config.toml"),
                "[repo]\n_allow_entrypoint_version_drift = false\n",
            )
            .unwrap(),
            "fork" => git(
                dir,
                &[
                    "remote",
                    "set-url",
                    "origin",
                    "https://github.com/elsewhere/decapod.git",
                ],
            ),
            "multiple_pushes" => {
                git(
                    dir,
                    &[
                        "remote",
                        "set-url",
                        "--add",
                        "--push",
                        "origin",
                        "https://github.com/DecapodLabs/decapod.git",
                    ],
                );
                git(
                    dir,
                    &[
                        "remote",
                        "set-url",
                        "--add",
                        "--push",
                        "origin",
                        "https://github.com/elsewhere/decapod.git",
                    ],
                );
            }
            "tamper" => fs::write(dir.join("CODEX.md"), "changed contract\n").unwrap(),
            "invalid_base_manifest" => fs::write(&manifest, "not json").unwrap(),
            _ => {}
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", "accepted source bundle"]);
        git(dir, &["branch", "master"]);
        let before = fs::read(dir.join("AGENTS.md")).unwrap();
        fs::write(dir.join("feature.txt"), "source work\n").unwrap();
        fs::write(
            dir.join(".decapod/managed/specs/INTENT.md"),
            "# Intent\n\nReviewed source work.\n",
        )
        .unwrap();
        if defect == "missing_docker" {
            fs::remove_file(dir.join(".decapod/managed/Dockerfile.decapod")).unwrap();
        } else if defect == "missing_manifest" {
            fs::remove_file(&manifest).unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-qm", "current source work"]);
        let ctx = ValidationContext::new();
        validate_publication_bundle_currency(&ctx, dir).unwrap();
        let failures = ctx.fails.lock().unwrap();
        if defect == "none" {
            assert!(failures.is_empty(), "{failures:?}");
            assert!(ctx.pass_count.load(Ordering::Relaxed) > 0);
        } else {
            assert!(!failures.is_empty(), "{defect} must fail closed");
            let detail = failures.join("\n");
            let expected = match defect {
                "missing_docker" => "missing .decapod/managed/Dockerfile.decapod",
                "missing_manifest" => "missing .decapod/managed/.manifest.json",
                "invalid_base_manifest" => "specs manifest",
                _ => "AGENTS.md",
            };
            assert!(detail.contains(expected), "{defect}: {detail}");
        }
        assert_eq!(fs::read(dir.join("AGENTS.md")).unwrap(), before);
    }
}

#[test]
fn source_currency_refreshes_only_generated_pins_when_evaluating_release_changes() {
    let fixture = crate::core::entrypoint_integrity::development_source_fixture();
    let dir = fixture.path();
    seed_publication_bundle(dir);
    for surface in crate::core::entrypoint_integrity::ENTRYPOINT_FILES {
        fs::write(
            dir.join(surface),
            crate::core::entrypoint_integrity::render_entrypoint_for_release(surface, "0.107.4")
                .unwrap(),
        )
        .unwrap();
    }
    let manifest = dir.join(".decapod/managed/.manifest.json");
    let docker = dir.join(".decapod/managed/Dockerfile.decapod");
    fs::write(&manifest, "{\"decapod_release\":\"0.0.0\"}").unwrap();
    fs::write(&docker, "ARG DECAPOD_VERSION=0.0.0\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "previous evaluating release"]);
    git(dir, &["branch", "master"]);
    fs::write(dir.join("feature.txt"), "new source work\n").unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "source without projection refresh"]);
    let stale = ValidationContext::new();
    validate_publication_bundle_currency(&stale, dir).unwrap();
    let failures = stale.fails.lock().unwrap().join("\n");
    assert!(
        failures.contains("Dockerfile.decapod") && failures.contains("managed/.manifest.json"),
        "{failures}"
    );
    assert!(
        !failures.contains("missing from base...HEAD: AGENTS.md"),
        "{failures}"
    );

    fs::write(
        &manifest,
        serde_json::json!({"decapod_release":env!("CARGO_PKG_VERSION")}).to_string(),
    )
    .unwrap();
    fs::write(
        &docker,
        format!("ARG DECAPOD_VERSION={}\n", env!("CARGO_PKG_VERSION")),
    )
    .unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", "refresh generated evaluating pins"]);
    let current = ValidationContext::new();
    validate_publication_bundle_currency(&current, dir).unwrap();
    assert_eq!(
        current.fail_count.load(Ordering::Relaxed),
        0,
        "{:?}",
        current.fails.lock().unwrap()
    );
    let diff = std::process::Command::new("git")
        .current_dir(dir)
        .args(["diff", "--name-only", "master...HEAD"])
        .output()
        .unwrap();
    let names = String::from_utf8(diff.stdout).unwrap();
    assert!(
        !names
            .lines()
            .any(|name| crate::core::entrypoint_integrity::ENTRYPOINT_FILES.contains(&name)),
        "{names}"
    );
}

/// Missing loadable governance at HEAD fails the gate even if files are
/// "inherited" from nowhere — presence/load is required.
#[test]
fn publication_bundle_currency_fails_when_plan_missing() {
    unsafe {
        std::env::remove_var("DECAPOD_VALIDATE_SKIP_GIT_GATES");
    }
    let tmp = tempdir().expect("tmpdir");
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "t@t.com"]);
    git(dir, &["config", "user.name", "t"]);
    seed_publication_bundle(dir);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "base"]);
    git(dir, &["checkout", "-b", "agent/test/missing-plan"]);
    fs::write(dir.join("app.txt"), "x\n").expect("app");
    git(dir, &["add", "app.txt"]);
    git(dir, &["commit", "-m", "app"]);
    crate::core::governance_document::remove_section(dir, "plan").expect("remove plan");

    let ctx = ValidationContext::new();
    validate_publication_bundle_currency(&ctx, dir).expect("gate runs");
    assert!(
        ctx.fail_count.load(Ordering::Relaxed) >= 1,
        "missing plan at HEAD must fail currency gate"
    );
}

#[test]
fn governance_paths_count_working_tree_receipt() {
    let tmp = tempdir().expect("tmpdir");
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "t@t.com"]);
    git(dir, &["config", "user.name", "t"]);
    let receipt = dir.join(VALIDATION_RECEIPT_PATH);
    fs::create_dir_all(receipt.parent().unwrap()).expect("gov dir");
    fs::write(&receipt, "{}\n").expect("base receipt");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "base"]);
    git(dir, &["checkout", "-b", "feature"]);
    fs::write(&receipt, "{\"rewritten\":true}\n").expect("dirty receipt");

    let changed =
        governance_paths_updated_vs_base(dir, "master", &[VALIDATION_RECEIPT_PATH]).expect("diff");
    assert!(
        changed.contains(VALIDATION_RECEIPT_PATH),
        "uncommitted receipt rewrite must count as PR participation: {changed:?}"
    );
}

#[test]
fn receipt_is_reusable_after_governance_only_commit() {
    let tmp = tempdir().expect("tmpdir");
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "t@t.com"]);
    git(dir, &["config", "user.name", "t"]);
    fs::write(dir.join("app.txt"), "base\n").expect("app");
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "base"]);
    let head = std::process::Command::new("git")
        .args(["-C", dir.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .expect("head");
    let revision = String::from_utf8_lossy(&head.stdout).trim().to_string();

    let trajectory = crate::core::trajectory::TrajectoryArtifact {
        schema_version: "1.1.0".to_string(),
        run_id: "run_reuse".to_string(),
        intent_id: None,
        task_id: Some("bugs_01test".to_string()),
        original_intent: "t".to_string(),
        derived_intent: "t".to_string(),
        destination: None,
        current_phase: None,
        next_transitions: Vec::new(),
        blockers: Vec::new(),
        active_boundaries: Vec::new(),
        repo_scope: Vec::new(),
        inspected_files: Vec::new(),
        modified_files: Vec::new(),
        declared_commands: Vec::new(),
        tool_calls: Vec::new(),
        loops: Vec::new(),
        checks: Vec::new(),
        evidence: Vec::new(),
        shortcut_risk_signals: Vec::new(),
        unresolved_assumptions: Vec::new(),
        completion_claim: None,
        proof_status: crate::core::trajectory::TrajectoryProofStatus::Passed,
        verdicts: crate::core::trajectory::TrajectoryVerdicts {
            intent_alignment: crate::core::trajectory::TrajectoryVerdict::Supported,
            boundary_discipline: crate::core::trajectory::TrajectoryVerdict::Supported,
            shortcut_risk: crate::core::trajectory::TrajectoryVerdict::Supported,
            completion_proof: crate::core::trajectory::TrajectoryVerdict::Supported,
        },
        artifact_hash: "sha256:traj".to_string(),
        custody: crate::core::custody::CustodyState::default(),
        execution_checkpoints: Vec::new(),
        defect_dispositions: Vec::new(),
        dependent_proofs: Vec::new(),
        check_disclosures: Vec::new(),
        intent_alignment_assessment: None,
    };
    let receipt = super::ValidationReceipt {
        schema_version: "1.0.0".to_string(),
        kind: "validation_receipt".to_string(),
        decapod_release: crate::core::entrypoint_integrity::RELEASE_VERSION.to_string(),
        git_revision: revision,
        repo_signal_fingerprint: "0".to_string(),
        trajectory_run_id: Some(trajectory.run_id.clone()),
        trajectory_artifact_hash: Some(trajectory.artifact_hash.clone()),
        validation_epoch: crate::core::validation_epoch::ValidationEpochMetadata {
            schema_version: "1.0.0".to_string(),
            epoch_id: "ve".to_string(),
            evaluator_identity: "t".to_string(),
            evaluator_set_hash: "sha256:00".to_string(),
            constitution_version: "t".to_string(),
            constitution_hash: "sha256:00".to_string(),
            validation_profile: "t".to_string(),
            validation_profile_hash: "sha256:00".to_string(),
            proof_rubric: "t".to_string(),
            proof_rubric_hash: "sha256:00".to_string(),
            generated_specs_manifest_hash: "sha256:00".to_string(),
            generated_specs_fingerprint: "0".to_string(),
            material_hashes: std::collections::BTreeMap::new(),
        },
        status: "ok".to_string(),
        pass_count: 1,
        fail_count: 0,
        warn_count: 0,
        elapsed_ms: 1,
        drift_findings: Vec::new(),
        temporary_artifacts_cleaned: 0,
        failures: Some(Vec::new()),
        warnings: Some(Vec::new()),
        gate_timings: None,
        parallelism: None,
        ci_prediction: None,
        receipt_hash: String::new(),
    }
    .with_recomputed_hash()
    .expect("hash");

    fs::create_dir_all(dir.join(".decapod")).expect("governance parent");
    fs::write(dir.join(VALIDATION_RECEIPT_PATH), "{}\n").expect("receipt");
    git(dir, &["add", VALIDATION_RECEIPT_PATH]);
    git(dir, &["commit", "-m", "receipt"]);

    assert!(
        receipt_is_reusable(dir, &receipt, &trajectory),
        "receipt must stay reusable when HEAD only added governance files"
    );
}

#[test]
fn canonical_first_commit_can_validate_before_receipt_issuance_with_retired_observations() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-b", "master"]);
    git(dir, &["config", "user.email", "test@example.invalid"]);
    git(dir, &["config", "user.name", "Tests"]);
    fs::write(dir.join("README"), "baseline").unwrap();
    fs::write(dir.join(".gitignore"), ".decapod/data/\n").unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "baseline"]);
    git(dir, &["checkout", "-b", "agent/test/first-receipt"]);
    crate::core::governance_document::begin_pr(dir, "first-receipt", "master").unwrap();
    seed_publication_bundle(dir);
    crate::core::governance_document::remove_section(dir, "validation").unwrap();
    crate::core::governance_document::write_section(
        dir,
        "jev",
        &serde_json::json!({
            "$schema": "https://decapod.dev/schemas/jev-observations-1.0.0.schema.json",
            "schema_version": "1.0.0",
            "kind": "jev_observation_ledger",
            "trajectory_run_id": "historical-unrelated-run",
            "runs": {}
        }),
    )
    .unwrap();
    git(dir, &["add", "."]);
    crate::core::governance_document::checkpoint(
        dir,
        "first",
        "Authored work before first validation",
        vec![],
    )
    .unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-m", "first checkpointed authored commit"]);
    let ctx = ValidationContext::new();
    validate_publication_bundle_currency(&ctx, dir).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert!(ctx.pass_count.load(Ordering::Relaxed) > 0);
}

fn release_pr_material_gate_fixture() -> crate::core::release_projection_drift::tests::Fixture {
    let fixture = crate::core::release_projection_drift::tests::Fixture::new();
    let repo = fixture.root.path();
    for args in [
        vec!["checkout", "-qb", "fixture/version-only-pr"],
        vec!["branch", "-f", "master", fixture.base.as_str()],
    ] {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(
        !crate::core::workspace::get_workspace_status(repo)
            .expect("read release PR fixture status")
            .git
            .is_protected,
        "fixture must exercise the feature-PR material gate, not protected-branch skip"
    );
    fixture
}

fn run_release_pr_material_gate(
    fixture: &crate::core::release_projection_drift::tests::Fixture,
) -> ValidationContext {
    let ctx = ValidationContext::new();
    super::validate_material_specs_mutation_with_release_evidence(
        &ctx,
        fixture.root.path(),
        [
            Some("pull_request".into()),
            Some(fixture.base.clone()),
            Some(fixture.head.clone()),
        ],
        true,
    )
    .unwrap();
    ctx
}

#[test]
fn material_specs_gate_accepts_initial_version_only_release_pr() {
    let fixture = release_pr_material_gate_fixture();
    let ctx = run_release_pr_material_gate(&fixture);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
}

#[test]
fn material_specs_gate_accepts_a_later_release_pr_metadata_commit() {
    let mut fixture = release_pr_material_gate_fixture();
    let repo = fixture.root.path();
    fs::write(
        repo.join("CHANGELOG.md"),
        "# Changelog\n\nUpdated release notes.\n",
    )
    .unwrap();
    for args in [
        vec!["add", "CHANGELOG.md"],
        vec!["commit", "-qm", "update release notes"],
    ] {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fixture.head = String::from_utf8(
        std::process::Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    fixture.refresh();
    let ctx = run_release_pr_material_gate(&fixture);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
}

#[test]
fn material_specs_gate_rejects_dirty_or_mixed_release_source() {
    for committed in [false, true] {
        let mut fixture = release_pr_material_gate_fixture();
        let repo = fixture.root.path();
        fs::write(repo.join("src/lib.rs"), "pub fn substantive_change() {}\n").unwrap();
        if committed {
            for args in [
                vec!["add", "src/lib.rs"],
                vec!["commit", "-qm", "mixed release source"],
            ] {
                assert!(
                    std::process::Command::new("git")
                        .arg("-C")
                        .arg(repo)
                        .args(args)
                        .status()
                        .unwrap()
                        .success()
                );
            }
            fixture.head = String::from_utf8(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(repo)
                    .args(["rev-parse", "HEAD"])
                    .output()
                    .unwrap()
                    .stdout,
            )
            .unwrap()
            .trim()
            .to_string();
        }
        fixture.refresh();
        let ctx = run_release_pr_material_gate(&fixture);
        assert_eq!(
            ctx.fail_count.load(Ordering::Relaxed),
            1,
            "committed={committed}"
        );
        assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
    }
}

fn fixture_revision(repo: &Path) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

#[test]
fn material_specs_gate_rejects_missing_or_invalid_ci_evidence_before_skips() {
    let fixture = release_pr_material_gate_fixture();
    let repo = fixture.root.path();
    git(repo, &["branch", "-f", "master", &fixture.head]);
    git(repo, &["checkout", "master"]);
    let good = [
        Some("push".into()),
        Some(fixture.base.clone()),
        Some(fixture.head.clone()),
    ];
    let mut cases = vec![[None, None, None]];
    for index in 0..3 {
        let mut absent = good.clone();
        absent[index] = None;
        cases.push(absent);
        let mut blank = good.clone();
        blank[index] = Some(String::new());
        cases.push(blank);
    }
    for bad in ["0".repeat(40), "a".repeat(40), "HEAD".into()] {
        let mut invalid = good.clone();
        invalid[1] = Some(bad);
        cases.push(invalid);
    }
    for evidence in cases {
        let ctx = ValidationContext::new();
        super::validate_material_specs_mutation_with_release_evidence(
            &ctx,
            repo,
            evidence.clone(),
            true,
        )
        .unwrap();
        assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1, "{evidence:?}");
        assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
        assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn material_specs_gate_executes_push_range_when_protected_base_equals_head() {
    for mixed in [false, true] {
        let mut fixture = release_pr_material_gate_fixture();
        let repo = fixture.root.path();
        if mixed {
            fs::write(
                repo.join("src/lib.rs"),
                "pub fn changed_without_spec() {}\n",
            )
            .unwrap();
            git(repo, &["add", "src/lib.rs"]);
            git(repo, &["commit", "-m", "source without authored spec"]);
            fixture.head = fixture_revision(repo);
            fixture.refresh();
        }
        git(repo, &["branch", "-f", "master", &fixture.head]);
        git(repo, &["checkout", "master"]);
        let ctx = ValidationContext::new();
        super::validate_material_specs_mutation_with_release_evidence(
            &ctx,
            repo,
            [
                Some("push".into()),
                Some(fixture.base.clone()),
                Some(fixture.head.clone()),
            ],
            true,
        )
        .unwrap();
        assert_eq!(ctx.fail_count.load(Ordering::Relaxed), u32::from(mixed));
        assert_eq!(ctx.pass_count.load(Ordering::Relaxed), u32::from(!mixed));
        assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn material_specs_gate_fails_when_detached_ci_base_is_unavailable() {
    let fixture = release_pr_material_gate_fixture();
    let repo = fixture.root.path();
    git(repo, &["checkout", "--detach", &fixture.head]);
    git(repo, &["branch", "-D", "master"]);
    let ctx = run_release_pr_material_gate(&fixture);
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
}

#[test]
fn material_specs_gate_compares_pr_head_not_new_base_specs_in_synthetic_merge() {
    for authored_on_head in [false, true] {
        let mut fixture = release_pr_material_gate_fixture();
        let repo = fixture.root.path();
        // Discard generated fixture projections before constructing immutable
        // Git history. This repository belongs only to this isolated test.
        git(repo, &["reset", "--hard", "HEAD"]);
        fs::write(
            repo.join("src/lib.rs"),
            "pub fn substantive_pr_change() {}\n",
        )
        .unwrap();
        if authored_on_head {
            let path = repo.join(crate::core::project_specs::LOCAL_PROJECT_SPECS_INTENT);
            let text = fs::read_to_string(&path).unwrap();
            fs::write(
                path,
                text.replace("Authored obligation", "PR-authored obligation"),
            )
            .unwrap();
        }
        git(repo, &["add", "."]);
        git(repo, &["commit", "-m", "feature change"]);
        fixture.head = fixture_revision(repo);
        git(repo, &["checkout", "master"]);
        let path = repo.join(crate::core::project_specs::LOCAL_PROJECT_SPECS_ARCHITECTURE);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            text.replace("Authored obligation", "New base obligation"),
        )
        .unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-m", "independent base specs"]);
        fixture.base = fixture_revision(repo);
        git(
            repo,
            &["update-ref", "refs/remotes/origin/master", &fixture.base],
        );
        git(
            repo,
            &[
                "merge",
                "--no-ff",
                "-m",
                "synthetic PR merge",
                &fixture.head,
            ],
        );
        fixture.refresh();
        let ctx = run_release_pr_material_gate(&fixture);
        assert_eq!(
            ctx.fail_count.load(Ordering::Relaxed),
            u32::from(!authored_on_head)
        );
        assert_eq!(
            ctx.pass_count.load(Ordering::Relaxed),
            u32::from(authored_on_head)
        );
        assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn material_specs_gate_preserves_explicit_local_and_manual_base_behavior() {
    let fixture = release_pr_material_gate_fixture();
    let repo = fixture.root.path();
    let ctx = ValidationContext::new();
    super::validate_material_specs_mutation_with_release_evidence(
        &ctx,
        repo,
        [None, None, None],
        false,
    )
    .unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    git(repo, &["branch", "-f", "master", &fixture.head]);
    git(repo, &["checkout", "master"]);
    let ctx = ValidationContext::new();
    super::validate_material_specs_mutation_with_release_evidence(
        &ctx,
        repo,
        [
            Some("workflow_dispatch".into()),
            Some(String::new()),
            Some(fixture.head.clone()),
        ],
        false,
    )
    .unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 1);
}

#[test]
fn material_specs_gate_provider_scope_is_canonical_and_git_root_bounded() {
    let root = tempdir().unwrap();
    let provider = root.path().join("provider");
    fs::create_dir(&provider).unwrap();
    assert!(!super::is_provider_validation_checkout(
        &provider, &provider
    ));
    git(&provider, &["init", "-q"]);
    assert!(super::is_provider_validation_checkout(&provider, &provider));
    for (path, expected) in [
        (provider.join(".ci-validation.owned"), true),
        (provider.join("fixture"), false),
        (provider.join("nested/.ci-validation.fixture"), false),
        (root.path().join("outside"), false),
    ] {
        fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-q"]);
        assert_eq!(
            super::is_provider_validation_checkout(&path, &provider),
            expected
        );
    }
    let nonroot = provider.join(".ci-validation.not-a-root");
    fs::create_dir(&nonroot).unwrap();
    assert!(!super::is_provider_validation_checkout(&nonroot, &provider));
    #[cfg(unix)]
    {
        let escape = provider.join(".ci-validation.symlink");
        std::os::unix::fs::symlink(root.path().join("outside"), &escape).unwrap();
        assert!(!super::is_provider_validation_checkout(&escape, &provider));
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&provider, &alias).unwrap();
        assert!(super::is_provider_validation_checkout(&alias, &provider));
    }
}

#[test]
fn material_specs_gate_wrapper_scopes_inherited_provider_environment() {
    const CHILD: &str = "DECAPOD_TEST_MATERIAL_SCOPE_ROOT";
    if let Some(root) = std::env::var_os(CHILD) {
        let ctx = ValidationContext::new();
        super::validate_material_specs_mutation(&ctx, Path::new(&root)).unwrap();
        let expected: u32 = std::env::var("DECAPOD_TEST_MATERIAL_SCOPE_FAILURES")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(ctx.fail_count.load(Ordering::Relaxed), expected);
        assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
        return;
    }
    let fixture = release_pr_material_gate_fixture();
    let other = tempdir().unwrap();
    for mode in [
        "unrelated",
        "checkout",
        "explicit",
        "manual-github",
        "manual-buildkite",
        "conflicting",
    ] {
        if mode.starts_with("manual") {
            let path = fixture
                .root
                .path()
                .join(crate::core::project_specs::LOCAL_PROJECT_SPECS_INTENT);
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, format!("{text}\nManual source proof obligation.\n")).unwrap();
        }
        let root = fixture.root.path();
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "core::validate::tests::material_specs_gate_wrapper_scopes_inherited_provider_environment", "--nocapture"])
            .env(CHILD, root)
            .env("DECAPOD_TEST_MATERIAL_SCOPE_FAILURES", if matches!(mode,"checkout"|"explicit"|"conflicting") {"1"} else {"0"})
            .env("GITHUB_ACTIONS", "true").env("BUILDKITE_BUILD_ID", "fixture-build")
            .env("GITHUB_WORKSPACE", if mode == "unrelated" || mode == "explicit" { other.path() } else { root })
            .env_remove("BUILDKITE_BUILD_CHECKOUT_PATH")
            .env_remove("GITHUB_EVENT_NAME")
            .env_remove("DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT")
            .env_remove("CHANGE_EVENT").env_remove("CHANGE_BASE").env_remove("CHANGE_HEAD");
        if mode == "explicit" {
            command.env("DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT", "1");
        }
        if mode.starts_with("manual") || mode == "conflicting" {
            command
                .env("CHANGE_EVENT", "workflow_dispatch")
                .env("CHANGE_BASE", "")
                .env("CHANGE_HEAD", &fixture.head);
        }
        if mode == "manual-github" {
            command.env("GITHUB_EVENT_NAME", "workflow_dispatch");
        }
        if mode == "conflicting" {
            command.env("GITHUB_EVENT_NAME", "pull_request");
        }
        let output = command.output().unwrap();
        assert!(output.status.success(), "mode={mode}: {output:?}");
    }
}

#[test]
fn material_specs_gate_accepts_only_bound_normalized_provider_snapshot() {
    const CHILD: &str = "DECAPOD_TEST_NORMALIZED_SNAPSHOT_ROOT";
    if let Some(root) = std::env::var_os(CHILD) {
        let ctx = ValidationContext::new();
        super::validate_material_specs_mutation(&ctx, Path::new(&root)).unwrap();
        let expected: u32 = std::env::var("DECAPOD_TEST_NORMALIZED_FAILURES")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(ctx.fail_count.load(Ordering::Relaxed), expected);
        assert_eq!(ctx.skip_count.load(Ordering::Relaxed), 0);
        if expected == 0 {
            assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
        }
        return;
    }
    let fixture = release_pr_material_gate_fixture();
    let root = fixture.root.path();
    let metadata = crate::core::readiness_profile::source::custody::ci_context::SnapshotMetadata {
        request: "a81bc02e-dc82-4b9f-8f15-2c389a012345".into(),
        source: fixture.head.clone(),
        base: fixture.base.clone(),
        source_ref: "refs/heads/fixture/version-only-pr".into(),
    };
    let tree = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD^{tree}"])
        .output()
        .unwrap();
    assert!(tree.status.success());
    let tree = String::from_utf8(tree.stdout).unwrap();
    let transport = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "commit-tree",
            tree.trim(),
            "-p",
            &fixture.head,
            "-m",
            &metadata.encode().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(transport.status.success(), "{transport:?}");
    let transport = String::from_utf8(transport.stdout).unwrap();
    let trigger = format!("refs/heads/decapod/preflight/{}", metadata.request);
    for mode in ["valid", "wrong-ref", "wrong-transport", "wrong-base"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "core::validate::tests::material_specs_gate_accepts_only_bound_normalized_provider_snapshot", "--nocapture"])
            .env(CHILD, root).env("GITHUB_WORKSPACE", root)
            .env_remove("BUILDKITE_BUILD_CHECKOUT_PATH")
            .env("GITHUB_ACTIONS", "true").env("GITHUB_EVENT_NAME", "push")
            .env("GITHUB_SHA", if mode == "wrong-transport" { fixture.head.as_str() } else { transport.trim() })
            .env("GITHUB_REF", if mode == "wrong-ref" { "refs/heads/master" } else { &trigger })
            .env("CHANGE_EVENT", "pull_request")
            .env("CHANGE_BASE", if mode == "wrong-base" { &fixture.head } else { &fixture.base })
            .env("CHANGE_HEAD", &fixture.head)
            .env("DECAPOD_VALIDATE_REQUIRE_CHANGE_CONTEXT", "1")
            .env("DECAPOD_TEST_NORMALIZED_FAILURES", if mode == "valid" { "0" } else { "1" })
            .output().unwrap();
        assert!(output.status.success(), "mode={mode}: {output:?}");
    }
}

fn obligation_gate_fixture() -> (tempfile::TempDir, Store) {
    let dir = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    crate::core::obligation::initialize_obligation_db(&store.root).unwrap();
    (dir, store)
}

#[test]
fn obligation_gate_rechecks_open_cached_completion_attempts() {
    use crate::core::obligation::{
        ObligationStatus, add_obligation, complete_obligation, get_obligation,
    };
    let (_dir, store) = obligation_gate_fixture();
    crate::plugins::health::initialize_health_db(&store.root).unwrap();
    let attempted = add_obligation(&store, "attempted", "medium", "", "unproved-claim").unwrap();
    complete_obligation(&store, &attempted, "attempt-state-commit").unwrap();
    assert_eq!(
        get_obligation(&store, &attempted).unwrap().status,
        ObligationStatus::Open
    );

    let ctx = ValidationContext::new();
    super::validate_obligations(&store, &ctx, false).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
}

#[test]
fn obligation_gate_accepts_fresh_evidence_and_ignores_unrelated_open_backlog() {
    use crate::core::obligation::{add_obligation, complete_obligation};
    use crate::plugins::health::{add_claim, initialize_health_db, record_proof};
    let (_dir, store) = obligation_gate_fixture();
    initialize_health_db(&store.root).unwrap();
    add_claim(&store, "gate-proof", "gate-proof", "FACT", "fixture").unwrap();
    record_proof(&store, "gate-proof", "fixture", "pass", 3600).unwrap();
    let leaf = add_obligation(&store, "proved-leaf", "medium", "", "gate-proof").unwrap();
    complete_obligation(&store, &leaf, "leaf-state-commit").unwrap();
    let root = add_obligation(&store, "proved-root", "medium", &leaf, "").unwrap();
    complete_obligation(&store, &root, "root-state-commit").unwrap();
    add_obligation(
        &store,
        "unrelated-open-backlog",
        "medium",
        "",
        "future-proof",
    )
    .unwrap();

    let ctx = ValidationContext::new();
    super::validate_obligations(&store, &ctx, false).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 1);
    assert!(
        crate::core::obligation::list_obligations(&store)
            .unwrap()
            .iter()
            .all(|node| node.status == crate::core::obligation::ObligationStatus::Open)
    );
}

#[test]
fn obligation_gate_rejects_transitively_incomplete_completion_attempt() {
    use crate::core::obligation::{add_obligation, complete_obligation};
    let (_dir, store) = obligation_gate_fixture();
    let leaf = add_obligation(&store, "unfinished-dependency", "medium", "", "").unwrap();
    let root = add_obligation(&store, "attempted-parent", "medium", &leaf, "").unwrap();
    complete_obligation(&store, &root, "parent-state-commit").unwrap();

    let ctx = ValidationContext::new();
    super::validate_obligations(&store, &ctx, false).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);

    complete_obligation(&store, &leaf, "leaf-state-commit").unwrap();
    let recovered = ValidationContext::new();
    super::validate_obligations(&store, &recovered, false).unwrap();
    assert_eq!(recovered.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(recovered.pass_count.load(Ordering::Relaxed), 1);
}

#[test]
fn obligation_gate_rechecks_legacy_met_without_a_completion_commit() {
    let (_dir, store) = obligation_gate_fixture();
    let id =
        crate::core::obligation::add_obligation(&store, "legacy-met", "medium", "", "").unwrap();
    {
        let conn = crate::core::db::Connection::open(crate::core::obligation::obligation_db_path(
            &store.root,
        ))
        .unwrap();
        conn.execute("UPDATE obligations SET status = 'met' WHERE id = ?1", [&id])
            .unwrap();
    }
    let ctx = ValidationContext::new();
    super::validate_obligations(&store, &ctx, false).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
}

#[test]
fn obligation_gate_rejects_legacy_blank_commit_as_a_failed_attempt() {
    let (_dir, store) = obligation_gate_fixture();
    let id =
        crate::core::obligation::add_obligation(&store, "legacy-blank", "medium", "", "").unwrap();
    {
        let conn = crate::core::db::Connection::open(crate::core::obligation::obligation_db_path(
            &store.root,
        ))
        .unwrap();
        conn.execute(
            "UPDATE obligations SET state_commit_root = ' ' WHERE id = ?1",
            [&id],
        )
        .unwrap();
    }
    let ctx = ValidationContext::new();
    super::validate_obligations(&store, &ctx, false).unwrap();
    assert_eq!(ctx.fail_count.load(Ordering::Relaxed), 1);
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
}

#[test]
fn obligation_gate_does_not_turn_malformed_requirements_into_a_pass() {
    use crate::core::obligation::{add_obligation, complete_obligation, obligation_db_path};
    let (_dir, store) = obligation_gate_fixture();
    let id = add_obligation(&store, "malformed-attempt", "medium", "", "").unwrap();
    complete_obligation(&store, &id, "state-commit").unwrap();
    {
        let conn = crate::core::db::Connection::open(obligation_db_path(&store.root)).unwrap();
        conn.execute(
            "UPDATE obligations SET required_proofs = '{' WHERE id = ?1",
            [&id],
        )
        .unwrap();
    }
    let ctx = ValidationContext::new();
    assert!(super::validate_obligations(&store, &ctx, false).is_err());
    assert_eq!(ctx.pass_count.load(Ordering::Relaxed), 0);
}

#[test]
fn obligation_gate_ignores_malformed_backlog_until_completion_or_dependency_requires_it() {
    use crate::core::obligation::{
        add_obligation, complete_obligation, get_obligation, list_obligations, obligation_db_path,
        validate_obligation_graph,
    };
    for attempted_dependency in [false, true] {
        let (_dir, store) = obligation_gate_fixture();
        let backlog = add_obligation(&store, "malformed-backlog", "medium", "", "").unwrap();
        let parent = add_obligation(&store, "future-parent", "medium", &backlog, "").unwrap();
        let ready = add_obligation(&store, "unrelated-ready", "medium", "", "").unwrap();
        complete_obligation(&store, &ready, "ready-state-commit").unwrap();
        {
            let conn = crate::core::db::Connection::open(obligation_db_path(&store.root)).unwrap();
            conn.execute(
                "UPDATE obligations SET required_proofs = '{' WHERE id = ?1",
                [&backlog],
            )
            .unwrap();
        }
        // Listing and full-graph inspection remain strict; readiness only owns
        // attempted nodes and their reachable dependencies.
        assert!(get_obligation(&store, &backlog).is_err());
        assert!(list_obligations(&store).is_err());
        assert!(validate_obligation_graph(&store).is_err());
        let unrelated = ValidationContext::new();
        super::validate_obligations(&store, &unrelated, false).unwrap();
        assert_eq!(unrelated.fail_count.load(Ordering::Relaxed), 0);
        assert_eq!(unrelated.pass_count.load(Ordering::Relaxed), 1);

        let attempted = if attempted_dependency {
            &parent
        } else {
            &backlog
        };
        complete_obligation(&store, attempted, "new-state-commit").unwrap();
        let required = ValidationContext::new();
        assert!(super::validate_obligations(&store, &required, false).is_err());
        assert_eq!(required.pass_count.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn evidence_collector_preserves_integrity_valid_compact_preparation_receipt() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    git(root, &["init", "-b", "master"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "user.name", "Tests"]);
    fs::write(root.join("README.md"), "receipt fixture").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "baseline"]);
    seed_publication_bundle(root);
    let path = root.join(".decapod/governance.json");
    let mut stored: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(stored["sections"]["validation"]["epoch_ref"].is_string());
    assert!(
        stored["sections"]["validation"]
            .get("validation_epoch")
            .is_none()
    );
    let observed = super::collect_evidence_artifacts(root).unwrap();
    assert_eq!(
        observed["validation_receipt"],
        stored["sections"]["validation"]["receipt_hash"]
            .as_str()
            .unwrap()
    );
    stored["sections"]["validation"]["receipt_hash"] = serde_json::json!("sha256:forged");
    fs::write(path, serde_json::to_vec(&stored).unwrap()).unwrap();
    assert!(super::collect_evidence_artifacts(root).is_err());
}

#[test]
fn risk_map_warning_recommends_supported_cli_command_and_clears_when_present() {
    use crate::cli::{Cli, Command, GovernCli, GovernCommand};
    use crate::plugins::policy::{PolicyCli, PolicyCommand, RiskmapSubcommand};
    use clap::Parser;

    let tmp = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: tmp.path().to_path_buf(),
    };

    let missing_ctx = ValidationContext::new();
    super::validate_risk_map(&store, &missing_ctx).unwrap();
    assert_eq!(missing_ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(missing_ctx.pass_count.load(Ordering::Relaxed), 0);
    assert_eq!(missing_ctx.warn_count.load(Ordering::Relaxed), 1);

    let warns = missing_ctx.warns.lock().unwrap();
    assert_eq!(warns.len(), 1);
    let warning = &warns[0];
    assert!(
        !warning.contains("decapod riskmap init"),
        "unsupported command leaked into warning: {warning}"
    );
    assert!(
        !warning.contains("decapod policy riskmap init"),
        "unsupported command leaked into warning: {warning}"
    );

    let recommended = warning
        .split('`')
        .nth(1)
        .expect("risk-map warning should contain a backticked command");
    assert_eq!(recommended, "decapod govern policy riskmap init");

    let args: Vec<&str> = recommended.split_whitespace().collect();
    let parsed = Cli::try_parse_from(args).expect("recommended command must parse");
    assert!(matches!(
        parsed.command,
        Command::Govern(GovernCli {
            command: GovernCommand::Policy(PolicyCli {
                command: PolicyCommand::Riskmap {
                    command: RiskmapSubcommand::Init
                }
            })
        })
    ));
    assert!(Cli::try_parse_from(["decapod", "riskmap", "init"]).is_err());
    assert!(Cli::try_parse_from(["decapod", "policy", "riskmap", "init"]).is_err());

    fs::write(store.root.join("RISKMAP.json"), "{\"zones\":[]}\n").unwrap();
    let present_ctx = ValidationContext::new();
    super::validate_risk_map(&store, &present_ctx).unwrap();
    assert_eq!(present_ctx.fail_count.load(Ordering::Relaxed), 0);
    assert_eq!(present_ctx.warn_count.load(Ordering::Relaxed), 0);
    assert_eq!(present_ctx.pass_count.load(Ordering::Relaxed), 1);
    assert!(present_ctx.warns.lock().unwrap().is_empty());
}

#[test]
fn untruncated_policy_transition_failures_preserve_full_diagnostic_line() {
    let tid = "a".repeat(64);
    let old_src = format!("sha256:{}", "1".repeat(64));
    let new_src = format!("sha256:{}", "2".repeat(64));
    let old_cmd = format!("sha256:{}", "3".repeat(64));
    let new_cmd = format!("sha256:{}", "4".repeat(64));
    let long_transition_failure = format!(
        "publication_readiness: READINESS_BLOCKED: ACCEPTED_REPOSITORY_CONTRACT_CHANGED: repository proof policy or proof-relevant source inventory changed without an active transition approval (transition_id={tid}, scope=repo.pr-readiness.v1, base={}, head={}, sources: {old_src} -> {new_src}, commands: {old_cmd} -> {new_cmd}, changed_paths=[\"pyproject.toml\", \"scripts/check_source.py\"]). Review and merge the exact diff at PR review, or supply an independently verified approval for scope `repo.pr-readiness.v1` via maintainer-signed receipt in DECAPOD_REPO_TRANSITION_APPROVAL or authenticated Cloud decision ID in DECAPOD_REPO_TRANSITION_DECISION_ID.",
        "b".repeat(40),
        "c".repeat(40),
    );
    assert!(long_transition_failure.len() > 300);

    let failures = vec![
        "unrelated check failed".to_string(),
        long_transition_failure.clone(),
    ];
    let extracted = super::untruncated_policy_transition_failures(&failures);
    assert_eq!(extracted, vec![long_transition_failure.as_str()]);
    assert!(extracted[0].contains(&format!("transition_id={tid}")));
    assert!(extracted[0].contains(&old_src) && extracted[0].contains(&new_src));
    assert!(extracted[0].contains("[\"pyproject.toml\", \"scripts/check_source.py\"]"));
    assert!(!extracted[0].contains("decapod govern policy approve"));

    // #2760: Rule decapod.policy.accepted_repository_contract, PROOF_PROFILE_RECONCILIATION_REQUIRED,
    // STALE_COMMAND_CONTRACT, and POLICY_TRANSITION_DECISION_REQUIRED must also never be truncated.
    let reconciliation_failure = format!(
        "Rule decapod.policy.accepted_repository_contract: Rule violated: Unreviewed source-inventory change — PROOF_PROFILE_RECONCILIATION_REQUIRED (classification=unreviewed_source_inventory_change, contract_field=proof.required_profile.reviewed_sources_digest, declared_reviewed_sources_digest={old_src}, observed_sources_digest={new_src}, changed_paths=[\"scripts/check.py\"])"
    );
    let stale_cmd_failure = format!(
        "Rule decapod.policy.accepted_repository_contract: STALE_COMMAND_CONTRACT (declared_reviewed_commands_digest={old_cmd}, observed_commands_digest={new_cmd})"
    );
    let decision_failure = format!(
        "POLICY_TRANSITION_DECISION_REQUIRED: transition_id={tid} changed_paths=[\".decapod/config.toml\"]"
    );
    let expanded_failures = vec![
        "plain warning".to_string(),
        reconciliation_failure.clone(),
        stale_cmd_failure.clone(),
        decision_failure.clone(),
    ];
    let extracted_expanded = super::untruncated_policy_transition_failures(&expanded_failures);
    assert_eq!(
        extracted_expanded,
        vec![
            reconciliation_failure.as_str(),
            stale_cmd_failure.as_str(),
            decision_failure.as_str(),
        ]
    );
}

#[test]
fn validate_project_config_toml_handles_agent_routing_valid_omitted_and_invalid() {
    let base_config = r#"schema_version = "1.0.0"

[init]
specs = true
ci = true
diagram_style = "mermaid"
entrypoints = ["AGENTS.md"]

[repo]
product_name = "routing-test"
product_summary = "Test repository for agent.routing config validation."
architecture_direction = "cli"
done_criteria = "Tests pass."
base_branch = "master"
primary_languages = ["Rust"]
detected_surfaces = ["cargo"]
container_workspaces = true
backend = "local"

[governance]
protected_paths = []
approval_categories = ["destructive_operations"]

[custody]
isolation = "container"

[tracker]
provider = "decapod"

[context]
declared_sources = []
"#;

    // 1. Omitted [agent] / [agent.routing] passes cleanly with zero warnings or failures.
    let tmp_omitted = tempdir().unwrap();
    fs::create_dir_all(tmp_omitted.path().join(".decapod")).unwrap();
    fs::write(tmp_omitted.path().join(".decapod/config.toml"), base_config).unwrap();
    let ctx_omitted = ValidationContext::new();
    super::validate_project_config_toml(&ctx_omitted, tmp_omitted.path()).unwrap();
    assert_eq!(
        ctx_omitted.fail_count.load(Ordering::Relaxed),
        0,
        "omitted [agent.routing] failures: {:?}",
        ctx_omitted.fails.lock().unwrap()
    );
    assert_eq!(
        ctx_omitted.warn_count.load(Ordering::Relaxed),
        0,
        "omitted [agent.routing] warnings: {:?}",
        ctx_omitted.warns.lock().unwrap()
    );

    // 2. Valid [agent.routing] with primary, secondary, tertiary passes cleanly.
    let tmp_valid = tempdir().unwrap();
    fs::create_dir_all(tmp_valid.path().join(".decapod")).unwrap();
    fs::write(
        tmp_valid.path().join(".decapod/config.toml"),
        format!(
            "{base_config}\n[agent.routing]\norchestrator_policy = \"primary_first\"\n\n[agent.routing.primary]\nharness = \"antigravity\"\nmodel = \"gemini-2.5-pro\"\n\n[agent.routing.secondary]\nharness = \"claude\"\nmodel = \"claude-sonnet-4-5\"\n\n[agent.routing.tertiary]\nharness = \"pincher\"\nmodel = \"meta/llama-3.3-70b-instruct\"\n"
        ),
    )
    .unwrap();
    let ctx_valid = ValidationContext::new();
    super::validate_project_config_toml(&ctx_valid, tmp_valid.path()).unwrap();
    assert_eq!(
        ctx_valid.fail_count.load(Ordering::Relaxed),
        0,
        "valid [agent.routing] failures: {:?}",
        ctx_valid.fails.lock().unwrap()
    );
    assert_eq!(
        ctx_valid.warn_count.load(Ordering::Relaxed),
        0,
        "valid [agent.routing] warnings: {:?}",
        ctx_valid.warns.lock().unwrap()
    );

    // 3. Invalid orchestrator_policy fails with actionable INVALID_CONFIG_SCHEMA diagnostic.
    let tmp_bad_policy = tempdir().unwrap();
    fs::create_dir_all(tmp_bad_policy.path().join(".decapod")).unwrap();
    fs::write(
        tmp_bad_policy.path().join(".decapod/config.toml"),
        format!("{base_config}\n[agent.routing]\norchestrator_policy = \"heuristic_guess\"\n"),
    )
    .unwrap();
    let ctx_bad_policy = ValidationContext::new();
    super::validate_project_config_toml(&ctx_bad_policy, tmp_bad_policy.path()).unwrap();
    assert!(ctx_bad_policy.fail_count.load(Ordering::Relaxed) >= 1);
    let policy_fails = ctx_bad_policy.fails.lock().unwrap();
    assert!(
        policy_fails
            .iter()
            .any(|msg| msg.contains("INVALID_CONFIG_SCHEMA") && msg.contains("orchestrator_policy")),
        "expected INVALID_CONFIG_SCHEMA for orchestrator_policy, got: {policy_fails:?}"
    );

    // 4. Empty harness fails with actionable INVALID_CONFIG_SCHEMA diagnostic.
    let tmp_bad_harness = tempdir().unwrap();
    fs::create_dir_all(tmp_bad_harness.path().join(".decapod")).unwrap();
    fs::write(
        tmp_bad_harness.path().join(".decapod/config.toml"),
        format!("{base_config}\n[agent.routing.primary]\nharness = \"\"\n"),
    )
    .unwrap();
    let ctx_bad_harness = ValidationContext::new();
    super::validate_project_config_toml(&ctx_bad_harness, tmp_bad_harness.path()).unwrap();
    assert!(ctx_bad_harness.fail_count.load(Ordering::Relaxed) >= 1);
    let harness_fails = ctx_bad_harness.fails.lock().unwrap();
    assert!(
        harness_fails
            .iter()
            .any(|msg| msg.contains("INVALID_CONFIG_SCHEMA")
                && msg.contains("[agent.routing.primary].harness")),
        "expected INVALID_CONFIG_SCHEMA for empty harness, got: {harness_fails:?}"
    );

    // 5. Valid local-only [agent.routing] with loopback endpoint & digest passes cleanly (#2940).
    let tmp_local_valid = tempdir().unwrap();
    fs::create_dir_all(tmp_local_valid.path().join(".decapod")).unwrap();
    fs::write(
        tmp_local_valid.path().join(".decapod/config.toml"),
        format!(
            "{base_config}\n[agent.routing.primary]\nharness = \"codex\"\nmodel = \"local-open-weight-test-7b\"\nprovider = \"ollama_compatible\"\nendpoint = \"http://127.0.0.1:11434\"\nrevision = \"rev-2026-01\"\ndigest = \"sha256:{}\"\nlocal_only = true\n",
            "a".repeat(64)
        ),
    )
    .unwrap();
    let ctx_local_valid = ValidationContext::new();
    super::validate_project_config_toml(&ctx_local_valid, tmp_local_valid.path()).unwrap();
    assert_eq!(
        ctx_local_valid.fail_count.load(Ordering::Relaxed),
        0,
        "valid local_only routing failures: {:?}",
        ctx_local_valid.fails.lock().unwrap()
    );
    assert_eq!(
        ctx_local_valid.warn_count.load(Ordering::Relaxed),
        0,
        "valid local_only routing warnings: {:?}",
        ctx_local_valid.warns.lock().unwrap()
    );

    // 6. Non-loopback endpoint with local_only = true fails with INVALID_CONFIG_SCHEMA (#2940).
    let tmp_local_bad = tempdir().unwrap();
    fs::create_dir_all(tmp_local_bad.path().join(".decapod")).unwrap();
    fs::write(
        tmp_local_bad.path().join(".decapod/config.toml"),
        format!(
            "{base_config}\n[agent.routing.primary]\nharness = \"codex\"\nendpoint = \"https://remote.example.invalid/v1\"\nlocal_only = true\n"
        ),
    )
    .unwrap();
    let ctx_local_bad = ValidationContext::new();
    super::validate_project_config_toml(&ctx_local_bad, tmp_local_bad.path()).unwrap();
    assert!(ctx_local_bad.fail_count.load(Ordering::Relaxed) >= 1);
    let local_bad_fails = ctx_local_bad.fails.lock().unwrap();
    assert!(
        local_bad_fails.iter().any(|msg| {
            msg.contains("INVALID_CONFIG_SCHEMA")
                && msg.contains("[agent.routing.primary].endpoint")
        }),
        "expected INVALID_CONFIG_SCHEMA for non-loopback local_only endpoint, got: {local_bad_fails:?}"
    );
}
