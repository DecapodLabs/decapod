use decapod::core::{context_capsule, intent_reconcile, project_specs, workspace};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

const BASE_REVIEW_SPECS: &[&str] = &[
    ".decapod/managed/specs/INTERFACES.md",
    ".decapod/managed/specs/ARCHITECTURE.md",
    ".decapod/managed/specs/SECURITY.md",
];
const OPERATIONS_SPEC: &str = ".decapod/managed/specs/OPERATIONS.md";

fn bin() -> PathBuf {
    fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).expect("resolve decapod binary")
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed:\nstdout={}\nstderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn run_decapod(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(bin());
    cmd.current_dir(dir)
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env("DECAPOD_AGENT_ID", "spec-mat-test")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_HEADLESS", "1")
        .args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("run decapod")
}

fn run_decapod_ok(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = run_decapod(dir, args, envs);
    assert!(
        out.status.success(),
        "decapod {:?} failed:\nstdout={}\nstderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write file");
}

fn commit_all(dir: &Path, msg: &str) -> String {
    run_git(dir, &["add", "-A"]);
    run_git(
        dir,
        &[
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-m",
            msg,
        ],
    );
    run_git(dir, &["rev-parse", "HEAD"])
}

struct FeatureFixture {
    _tmp: TempDir,
    main_root: PathBuf,
    worktree: PathBuf,
    password: String,
    base_oid: String,
}

fn setup_feature_repo() -> FeatureFixture {
    let tmp = TempDir::new().expect("tmpdir");
    let main_root = tmp.path().to_path_buf();

    run_git(&main_root, &["init", "-b", "master"]);
    run_git(&main_root, &["config", "user.name", "Decapod Test"]);
    run_git(
        &main_root,
        &["config", "user.email", "test@example.invalid"],
    );

    write_file(
        &main_root,
        "src/internal_math.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
    );
    write_file(
        &main_root,
        "Dockerfile",
        "FROM alpine:3.20\nCMD [\"/bin/true\"]\n",
    );
    write_file(
        &main_root,
        ".github/workflows/ci.yml",
        "name: CI\non: [push]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n",
    );
    write_file(
        &main_root,
        "scripts/bump_image.sh",
        "#!/usr/bin/env sh\necho baseline-tag\n",
    );
    write_file(&main_root, "src/cli.rs", "pub enum Commands { Status }\n");

    run_decapod_ok(
        &main_root,
        &[
            "init",
            "--force",
            "--product-summary",
            "Materiality fixture service for verifying living spec obligations.",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
        ],
        &[],
    );
    let cfg_path = main_root.join(".decapod/config.toml");
    let mut cfg = fs::read_to_string(&cfg_path).expect("read config.toml");
    cfg.push_str("\n[workspace]\nmin_free_bytes = 0\n");
    fs::write(&cfg_path, cfg).expect("write workspace min_free_bytes");

    let acquire_out = run_decapod_ok(&main_root, &["session", "acquire"], &[]);
    let password = acquire_out
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("session password");

    let _initial_oid = commit_all(&main_root, "initial scaffold");

    let todo_out = run_decapod_ok(
        &main_root,
        &[
            "todo",
            "add",
            "Materiality fixture task",
            "--format",
            "json",
        ],
        &[("DECAPOD_SESSION_PASSWORD", &password)],
    );
    let todo_json: Value = serde_json::from_str(
        todo_out
            .lines()
            .skip_while(|l| !l.trim_start().starts_with('{'))
            .collect::<Vec<_>>()
            .join("\n")
            .as_str(),
    )
    .expect("parse todo add json");
    let task_id = todo_json["id"].as_str().expect("todo id").to_string();

    run_decapod_ok(
        &main_root,
        &["todo", "claim", "--id", &task_id],
        &[("DECAPOD_SESSION_PASSWORD", &password)],
    );

    let branch = format!("agent/spec-mat-test/{task_id}-materiality");
    let ws_out = run_decapod_ok(
        &main_root,
        &["workspace", "ensure", "--branch", &branch],
        &[("DECAPOD_SESSION_PASSWORD", &password)],
    );
    let ws_line = ws_out
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .expect("workspace ensure json");
    let ws_json: Value = serde_json::from_str(ws_line).expect("parse workspace json");
    let worktree = PathBuf::from(ws_json["worktree_path"].as_str().expect("worktree_path"));

    run_decapod_ok(
        &worktree,
        &["docs", "ingest"],
        &[("DECAPOD_SESSION_PASSWORD", &password)],
    );
    run_decapod_ok(
        &worktree,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
        &[("DECAPOD_SESSION_PASSWORD", &password)],
    );
    let base_oid = commit_all(&worktree, "baseline refreshed specs");
    // Advance master to match the clean refreshed baseline (equivalent to merged setup PR)
    run_git(&main_root, &["merge", "--ff-only", &base_oid]);

    FeatureFixture {
        _tmp: tmp,
        main_root,
        worktree,
        password,
        base_oid,
    }
}

fn review_spec_cli(
    worktree: &Path,
    password: &str,
    path: &str,
    disposition: &str,
    reason: &str,
) -> std::process::Output {
    run_decapod(
        worktree,
        &[
            "govern",
            "plan",
            "review-spec",
            "--path",
            path,
            "--disposition",
            disposition,
            "--reason",
            reason,
        ],
        &[("DECAPOD_SESSION_PASSWORD", password)],
    )
}

fn review_specs_ok(worktree: &Path, password: &str, specs: &[&str], reason: &str) {
    for spec in specs {
        let out = review_spec_cli(worktree, password, spec, "unchanged-with-reason", reason);
        assert!(
            out.status.success(),
            "review-spec failed for {spec}:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn run_pre_build_validate(root: &Path) -> Value {
    let out = run_decapod(root, &["validate", "--pre-build", "--format", "json"], &[]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "parse pre-build-validate json failed ({e}):\nstdout={stdout}\nstderr={}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn material_specs_diff_check(report: &Value) -> &Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|c| c["id"] == "material_specs_diff")
        .unwrap_or_else(|| panic!("material_specs_diff check present in: {report}"))
}

/// Fixture 1: Routine internal behavior-preserving change fails FINGERPRINT_ONLY_SPECS
/// when unreviewed, rejects trivial/boilerplate reasons, and passes all gates once
/// fresh substantive unchanged-with-reason reviews are recorded with zero prose churn.
#[test]
fn fixture1_routine_internal_change_admitted_only_with_fresh_reviewed_attestation() {
    let fx = setup_feature_repo();

    write_file(
        &fx.worktree,
        "src/internal_math.rs",
        "pub fn add(a: i32, b: i32) -> i32 {\n    // behavior-preserving internal formatting\n    a.wrapping_add(b)\n}\n",
    );
    run_decapod_ok(
        &fx.worktree,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
        &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
    );
    let unreviewed_head = commit_all(&fx.worktree, "routine internal refactor + refresh only");

    // 1. Identical unreviewed fingerprint-only change MUST fail FINGERPRINT_ONLY_SPECS
    let err = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        "master",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("FINGERPRINT_ONLY_SPECS"),
        "unexpected error: {err}"
    );

    let ws_err = workspace::ensure_material_specs_change_in_pr(&fx.worktree, "master")
        .unwrap_err()
        .to_string();
    assert!(
        ws_err.contains("FINGERPRINT_ONLY_SPECS"),
        "unexpected workspace error: {ws_err}"
    );

    let pbv_unreviewed = run_pre_build_validate(&fx.worktree);
    let pbv_check = material_specs_diff_check(&pbv_unreviewed);
    assert_eq!(pbv_check["status"], "fail");
    assert!(
        pbv_check["message"]
            .as_str()
            .unwrap_or_default()
            .contains("FINGERPRINT_ONLY_SPECS"),
        "expected FINGERPRINT_ONLY_SPECS in pre-build-validate: {pbv_check}"
    );

    let reconcile_unreviewed =
        intent_reconcile::reconcile_with_base(&fx.worktree, Some(&fx.base_oid)).expect("reconcile");
    let impact_unreviewed = reconcile_unreviewed
        .change_impact
        .expect("change_impact present");
    assert!(
        impact_unreviewed
            .findings
            .iter()
            .any(|f| f.code == "authored_spec_review_needed"),
        "unreviewed change must report authored_spec_review_needed"
    );
    assert_eq!(impact_unreviewed.head_commit, unreviewed_head);

    // 2. Trivial / boilerplate reasons MUST be rejected
    for trivial in [
        "lgtm",
        "routine change",
        "no change",
        "unchanged",
        "ok",
        "n/a",
    ] {
        let res = review_spec_cli(
            &fx.worktree,
            &fx.password,
            BASE_REVIEW_SPECS[0],
            "unchanged-with-reason",
            trivial,
        );
        assert!(
            !res.status.success(),
            "trivial reason '{trivial}' must be rejected"
        );
    }

    // 3. Record fresh substantive unchanged-with-reason reviews across all required specs
    review_specs_ok(
        &fx.worktree,
        &fx.password,
        BASE_REVIEW_SPECS,
        "Inspected src/internal_math.rs internal helper refactor; public interfaces, architecture boundaries, and security posture remain unchanged",
    );
    let reviewed_head = commit_all(
        &fx.worktree,
        "record fresh unchanged-with-reason spec reviews",
    );

    // 4. All materiality gates MUST now admit the candidate with zero authored prose churn
    let verdict_local = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        "master",
        None,
    )
    .expect("local materiality evaluator should admit fresh reviewed routine change");
    assert!(!verdict_local.report.has_material_change);
    assert!(matches!(
        verdict_local.outcome,
        project_specs::SpecMaterialityOutcome::ReviewedUnchangedAttested { .. }
    ));

    let verdict_immutable = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        &fx.base_oid,
        Some(&reviewed_head),
    )
    .expect("immutable ref evaluator should admit fresh reviewed routine change");
    assert!(matches!(
        verdict_immutable.outcome,
        project_specs::SpecMaterialityOutcome::ReviewedUnchangedAttested { .. }
    ));

    workspace::ensure_material_specs_change_in_pr(&fx.worktree, "master")
        .expect("workspace publication gate should admit fresh reviewed routine change");

    project_specs::verify_publication_spec_reviews(&fx.worktree, "master", None)
        .expect("publication spec review check should admit fresh reviewed routine change");

    let pbv_reviewed = run_pre_build_validate(&fx.worktree);
    let pbv_pass = material_specs_diff_check(&pbv_reviewed);
    assert_eq!(
        pbv_pass["status"], "pass",
        "pre-build-validate should pass after fresh unchanged-with-reason reviews: {pbv_pass}"
    );

    let reconcile_reviewed =
        intent_reconcile::reconcile_with_base(&fx.worktree, Some(&fx.base_oid)).expect("reconcile");
    let impact_reviewed = reconcile_reviewed
        .change_impact
        .expect("change_impact present");
    assert!(
        !impact_reviewed
            .findings
            .iter()
            .any(|f| f.code == "authored_spec_review_needed"),
        "reviewed change must not report missing review: {:?}",
        impact_reviewed.findings
    );
    assert!(
        impact_reviewed
            .findings
            .iter()
            .any(|f| f.code == "authored_spec_review_attested"),
        "reviewed change must report authored_spec_review_attested: {:?}",
        impact_reviewed.findings
    );
}

/// Fixture 2: Material contract-bearing changes (.decapod/config.toml, workflows,
/// public CLI/RPC/schema surfaces) fail closed with SPEC_MATERIALITY_CONTRADICTION
/// when agent attempts unchanged-with-reason without an explicit resolved human decision.
#[test]
fn fixture2_material_contract_changes_reject_falsified_unchanged_with_reason() {
    // 2a: .decapod/config.toml contract-bearing change ([custody] isolation)
    {
        let fx = setup_feature_repo();
        let cfg_path = fx.worktree.join(".decapod/config.toml");
        let cfg = fs::read_to_string(&cfg_path).expect("read config.toml");
        let updated = cfg.replace("isolation = \"worktree\"", "isolation = \"container\"");
        assert_ne!(cfg, updated, "expected isolation setting in config.toml");
        fs::write(&cfg_path, updated).expect("write config.toml");
        run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "specs.refresh", "--params", "{}"],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "alter custody isolation contract");

        review_specs_ok(
            &fx.worktree,
            &fx.password,
            &[
                BASE_REVIEW_SPECS[0],
                BASE_REVIEW_SPECS[1],
                BASE_REVIEW_SPECS[2],
                OPERATIONS_SPEC,
            ],
            "Claiming config custody change does not alter living specification contracts",
        );
        commit_all(
            &fx.worktree,
            "falsified unchanged-with-reason on config contract",
        );

        let err = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("SPEC_MATERIALITY_CONTRADICTION"),
            "expected SPEC_MATERIALITY_CONTRADICTION for config custody edit, got: {err}"
        );
    }

    // 2b: Public CLI/RPC/schema contract change (schemas/*.schema.json + src/cli.rs)
    {
        let fx = setup_feature_repo();
        write_file(
            &fx.worktree,
            "schemas/public_api.schema.json",
            "{\"type\":\"object\",\"properties\":{\"version\":{\"type\":\"integer\"}}}\n",
        );
        write_file(
            &fx.worktree,
            "src/cli.rs",
            "pub enum Commands { Status, Deploy }\n#[arg(long)]\npub struct DeployArgs { pub force: bool }\n",
        );
        run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "specs.refresh", "--params", "{}"],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "add public schema and CLI command");

        review_specs_ok(
            &fx.worktree,
            &fx.password,
            BASE_REVIEW_SPECS,
            "Claiming new CLI command and schema require no INTERFACES.md update",
        );
        commit_all(
            &fx.worktree,
            "falsified unchanged-with-reason on public CLI/schema",
        );

        let err = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("SPEC_MATERIALITY_CONTRADICTION"),
            "expected SPEC_MATERIALITY_CONTRADICTION for public CLI/schema edit, got: {err}"
        );

        // Positive control: explicit human decision resolution admits the reviewed contract
        let req_out = review_spec_cli(
            &fx.worktree,
            &fx.password,
            BASE_REVIEW_SPECS[0],
            "requires-decision",
            "Human must decide whether schema addition defers INTERFACES.md rewrite",
        );
        assert!(
            req_out.status.success(),
            "requires-decision failed: {}",
            String::from_utf8_lossy(&req_out.stderr)
        );
        run_decapod_ok(
            &fx.worktree,
            &[
                "govern",
                "plan",
                "resolve-spec-review",
                "--path",
                BASE_REVIEW_SPECS[0],
                "--decision-ref",
                "human:decision-2217-interfaces",
                "--reason",
                "Maintainer explicitly accepted deferring interface doc expansion to follow-up PR",
            ],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "record resolved human decision");

        let verdict = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .expect("resolved human decision_ref should admit reviewed contract");
        assert!(matches!(
            verdict.outcome,
            project_specs::SpecMaterialityOutcome::ReviewedUnchangedAttested { .. }
        ));
    }
}

/// Fixture 3: Post-review code edit (committed or uncommitted) OR base branch
/// advancement immediately invalidates recorded unchanged-with-reason reviews
/// with STALE_SPEC_REVIEW.
#[test]
fn fixture3_post_review_edit_or_base_advance_fails_stale_spec_review() {
    let fx = setup_feature_repo();

    write_file(
        &fx.worktree,
        "src/internal_math.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n",
    );
    run_decapod_ok(
        &fx.worktree,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
        &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
    );
    commit_all(&fx.worktree, "routine internal edit");

    review_specs_ok(
        &fx.worktree,
        &fx.password,
        BASE_REVIEW_SPECS,
        "Inspected src/internal_math.rs saturating_add helper; no external interface or architecture impact",
    );
    commit_all(&fx.worktree, "record valid reviews");
    project_specs::verify_spec_materiality_or_reviewed_attestation(&fx.worktree, "master", None)
        .expect("fresh reviews pass before post-review mutation");

    // 3a: Subsequent code edit invalidates review immediately as STALE_SPEC_REVIEW
    write_file(
        &fx.worktree,
        "src/internal_math.rs",
        "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b).saturating_add(0) }\n",
    );
    let err_uncommitted = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        "master",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err_uncommitted.contains("STALE_SPEC_REVIEW"),
        "uncommitted post-review edit must fail STALE_SPEC_REVIEW, got: {err_uncommitted}"
    );
    commit_all(&fx.worktree, "post-review code edit");
    let err_committed = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        "master",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err_committed.contains("STALE_SPEC_REVIEW"),
        "committed post-review edit must fail STALE_SPEC_REVIEW, got: {err_committed}"
    );

    // Re-review against current state so it passes again
    run_decapod_ok(
        &fx.worktree,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
        &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
    );
    review_specs_ok(
        &fx.worktree,
        &fx.password,
        BASE_REVIEW_SPECS,
        "Re-inspected src/internal_math.rs after post-review edit; contracts remain unchanged",
    );
    commit_all(&fx.worktree, "re-review after edit");
    project_specs::verify_spec_materiality_or_reviewed_attestation(&fx.worktree, "master", None)
        .expect("re-reviewed change passes before base advance");

    // 3b: Advance base branch `master` in main repo -> reviewed_diff_fingerprint MUST go stale!
    write_file(&fx.main_root, "NOTES.md", "upstream master advanced\n");
    commit_all(&fx.main_root, "advance master base");

    let err_base_advanced = project_specs::verify_spec_materiality_or_reviewed_attestation(
        &fx.worktree,
        "master",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(
        err_base_advanced.contains("STALE_SPEC_REVIEW"),
        "advancing base branch must immediately fail STALE_SPEC_REVIEW, got: {err_base_advanced}"
    );
}

/// Fixture 4: Negative control proving NO path-name-only exemption exists:
/// operational scripts, Dockerfile image bumps, and workflow tweaks cannot
/// silently bypass materiality or OPERATIONS.md review obligations.
#[test]
fn fixture4_no_path_name_only_exemption_negative_control() {
    // 4a: Operational script change requires OPERATIONS.md review (never silently bypassed)
    {
        let fx = setup_feature_repo();
        write_file(
            &fx.worktree,
            "scripts/bump_image.sh",
            "#!/usr/bin/env sh\necho bumped-image-tag-v2\n",
        );
        run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "specs.refresh", "--params", "{}"],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "modify operational script");

        // Unreviewed script change must fail pre-build-validate and evaluator
        let pbv = run_pre_build_validate(&fx.worktree);
        let check = material_specs_diff_check(&pbv);
        assert_eq!(
            check["status"], "fail",
            "script change must not bypass pre-build-validate"
        );

        // Reviewing only the 3 base specs without OPERATIONS.md must STILL fail
        review_specs_ok(
            &fx.worktree,
            &fx.password,
            BASE_REVIEW_SPECS,
            "Reviewed base specs only while omitting operational runbook review",
        );
        commit_all(&fx.worktree, "review base specs without OPERATIONS.md");
        let missing_ops_err = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            missing_ops_err.contains("OPERATIONS.md"),
            "operational script change must require OPERATIONS.md review, got: {missing_ops_err}"
        );
    }

    // 4b: Dockerfile base image bump cannot bypass via unchanged-with-reason
    {
        let fx = setup_feature_repo();
        write_file(
            &fx.worktree,
            "Dockerfile",
            "FROM alpine:3.21\nCMD [\"/bin/true\"]\n",
        );
        run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "specs.refresh", "--params", "{}"],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "bump Dockerfile base image");

        review_specs_ok(
            &fx.worktree,
            &fx.password,
            &[
                BASE_REVIEW_SPECS[0],
                BASE_REVIEW_SPECS[1],
                BASE_REVIEW_SPECS[2],
                OPERATIONS_SPEC,
            ],
            "Claiming Dockerfile base image bump is routine with no operational or security impact",
        );
        commit_all(&fx.worktree, "unchanged-with-reason on Dockerfile bump");
        let err = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("SPEC_MATERIALITY_CONTRADICTION"),
            "Dockerfile bump must fail SPEC_MATERIALITY_CONTRADICTION, got: {err}"
        );
    }

    // 4c: Workflow change cannot bypass via unchanged-with-reason
    {
        let fx = setup_feature_repo();
        write_file(
            &fx.worktree,
            ".github/workflows/ci.yml",
            "name: CI\non: [push]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo updated-step\n",
        );
        run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "specs.refresh", "--params", "{}"],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        commit_all(&fx.worktree, "update workflow step");

        review_specs_ok(
            &fx.worktree,
            &fx.password,
            &[
                BASE_REVIEW_SPECS[0],
                BASE_REVIEW_SPECS[1],
                BASE_REVIEW_SPECS[2],
                OPERATIONS_SPEC,
            ],
            "Claiming CI workflow modification leaves operational and security contracts untouched",
        );
        commit_all(&fx.worktree, "unchanged-with-reason on workflow edit");
        let err = project_specs::verify_spec_materiality_or_reviewed_attestation(
            &fx.worktree,
            "master",
            None,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("SPEC_MATERIALITY_CONTRADICTION"),
            "workflow change must fail SPEC_MATERIALITY_CONTRADICTION, got: {err}"
        );
    }
}

/// Fixture 5: Scoped provenance-bound runbook retrieval returns only relevant
/// authored sections (stripping generated blocks and preserving fenced `#` comments)
/// with exact spec_input_hash, repo_signal_fingerprint, path, section, and
/// material_hash provenance, while legacy core|interfaces|plugins scopes stay unchanged.
#[test]
fn fixture5_scoped_provenance_bound_runbook_retrieval_and_legacy_stability() {
    let fx = setup_feature_repo();

    let ops_path = fx
        .worktree
        .join(project_specs::LOCAL_PROJECT_SPECS_OPERATIONS);
    let custom_ops = r#"# OPERATIONS.md

## Database Failover Runbook

Promote the warm standby replica when primary WAL replication stalls:

```bash
# Verify standby lag before promotion
pg_ctl -D /var/lib/postgresql/data promote
# Confirm read-write acceptance
psql -c "SELECT pg_is_in_recovery();"
```

Verify connection poolers drain cleanly within 30 seconds.

## Buildkite Runner Recovery

Restart stuck ephemeral runner agents and purge orphaned container leases:

```bash
# Clear dead agent slots
buildkite-agent stop --graceful
```

### Redis Cache Eviction Procedure

Flush stale session keys by prefix during cache pressure incidents without restarting the cluster.

<!-- decapod:codebase-attestation:start -->
GENERATED_ATTESTATION_SENTINEL_MUST_NOT_LEAK_INTO_CAPSULE
<!-- decapod:codebase-attestation:end -->
"#;
    fs::write(&ops_path, custom_ops).expect("write OPERATIONS.md");

    run_decapod_ok(
        &fx.worktree,
        &["rpc", "--op", "specs.refresh", "--params", "{}"],
        &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
    );

    let full_ops_raw = fs::read_to_string(&ops_path).expect("read refreshed OPERATIONS.md");
    let expected_material_hash = project_specs::material_spec_body_hash(&full_ops_raw);
    let expected_spec_input_hash =
        project_specs::spec_input_hash(&fx.worktree).expect("spec_input_hash");
    let expected_repo_fp = project_specs::repo_signal_fingerprint(&fx.worktree).expect("repo fp");

    // Query via RPC with --scope operations and --scope runbooks
    for scope in ["operations", "runbooks"] {
        let params = serde_json::json!({
            "topic": "database failover standby replica promote",
            "scope": scope,
            "limit": 4
        })
        .to_string();
        let rpc_out = run_decapod_ok(
            &fx.worktree,
            &["rpc", "--op", "context.capsule.query", "--params", &params],
            &[("DECAPOD_SESSION_PASSWORD", &fx.password)],
        );
        let resp: Value = serde_json::from_str(&rpc_out).expect("parse rpc json");
        assert_eq!(resp["success"], true, "{resp}");
        let capsule = &resp["result"];

        assert_eq!(capsule["scope"], scope);
        assert_eq!(capsule["spec_input_hash"], expected_spec_input_hash);
        assert_eq!(capsule["repo_signal_fingerprint"], expected_repo_fp);

        let sources = capsule["sources"].as_array().expect("sources");
        assert_eq!(
            sources.len(),
            1,
            "expected ONLY the relevant failover runbook section, got: {sources:?}"
        );
        assert_eq!(
            sources[0]["path"],
            project_specs::LOCAL_PROJECT_SPECS_OPERATIONS
        );
        assert_eq!(sources[0]["section"], "Database Failover Runbook");

        let snippets = capsule["snippets"].as_array().expect("snippets");
        assert_eq!(snippets.len(), 1);
        let snippet_text = snippets[0]["text"].as_str().expect("snippet text");
        assert!(snippet_text.contains("pg_ctl -D /var/lib/postgresql/data promote"));
        assert!(
            snippet_text.contains("# Verify standby lag before promotion"),
            "fenced bash comment must stay intact inside section"
        );
        assert!(
            !snippet_text.contains("Buildkite Runner Recovery"),
            "unrelated runbook section must be excluded"
        );
        assert!(
            !snippet_text.contains("Redis Cache Eviction"),
            "unrelated subsection must be excluded"
        );
        assert!(
            !snippet_text.contains("GENERATED_ATTESTATION_SENTINEL"),
            "auto-generated attestation block must be stripped"
        );
        assert!(
            !snippet_text.contains("decapod:codebase-attestation"),
            "auto-generated marker must not leak"
        );
        assert!(
            snippet_text.len() < full_ops_raw.len(),
            "scoped snippet ({} bytes) must be strictly smaller than full spec ({} bytes)",
            snippet_text.len(),
            full_ops_raw.len()
        );
        println!(
            "[2217-retrieval] scope={scope} full_spec_bytes={} scoped_snippet_bytes={} reduction_pct={:.1}%",
            full_ops_raw.len(),
            snippet_text.len(),
            (1.0 - (snippet_text.len() as f64 / full_ops_raw.len() as f64)) * 100.0
        );

        let selected = capsule["selection"]["selected"]
            .as_array()
            .expect("selection.selected");
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0]["authority"], "authored_repository_context");
        assert_eq!(selected[0]["binding"], "advisory");
        assert_eq!(
            selected[0]["source_layer"],
            "authored_repository_operational_context"
        );
        assert_eq!(selected[0]["source_hash"], expected_material_hash);
        let reasons: Vec<&str> = selected[0]["reasons"]
            .as_array()
            .expect("reasons")
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert!(
            reasons.contains(&format!("material_hash:{expected_material_hash}").as_str()),
            "missing material_hash provenance in reasons: {reasons:?}"
        );
        assert!(
            reasons.contains(&format!("spec_input_hash:{expected_spec_input_hash}").as_str()),
            "missing spec_input_hash provenance in reasons: {reasons:?}"
        );
        assert!(
            reasons.contains(&format!("repo_signal_fingerprint:{expected_repo_fp}").as_str()),
            "missing repo_signal_fingerprint provenance in reasons: {reasons:?}"
        );
    }

    // Also verify --scope specs works across all living specs and returns targeted section
    let specs_capsule = context_capsule::query_embedded_capsule(
        &fx.worktree,
        "redis cache eviction prefix",
        "specs",
        None,
        None,
        4,
    )
    .expect("specs scope capsule");
    assert!(
        specs_capsule.sources.iter().any(|s| {
            s.path == project_specs::LOCAL_PROJECT_SPECS_OPERATIONS
                && s.section == "Redis Cache Eviction Procedure"
        }),
        "expected Redis subsection in specs scope: {:?}",
        specs_capsule.sources
    );

    // Legacy core / interfaces / plugins scopes remain deterministic and untouched
    let legacy_a = context_capsule::query_embedded_capsule(
        &fx.worktree,
        "validation liveness",
        "interfaces",
        Some("test_legacy"),
        None,
        5,
    )
    .expect("legacy interfaces capsule 1");
    let legacy_b = context_capsule::query_embedded_capsule(
        &fx.worktree,
        "validation liveness",
        "interfaces",
        Some("test_legacy"),
        None,
        5,
    )
    .expect("legacy interfaces capsule 2");
    assert_eq!(legacy_a.capsule_hash, legacy_b.capsule_hash);
    assert!(
        legacy_a
            .sources
            .iter()
            .all(|s| s.path.starts_with("interfaces/")),
        "legacy interfaces scope must stay isolated to constitution interfaces"
    );
}

#[cfg(unix)]
#[test]
fn materiality_fingerprint_preserves_executable_mode_before_and_after_commit() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().expect("new temporary repository");
    let root = dir.path();
    run_git(root, &["init", "-q", "-b", "master"]);
    run_git(root, &["config", "user.name", "Spec Review Fixture"]);
    run_git(root, &["config", "user.email", "fixture@example.invalid"]);
    run_git(root, &["config", "core.filemode", "true"]);
    let path = root.join("fixture.txt");
    fs::write(&path, "ordinary source\n").expect("write source");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("set source mode");
    run_git(root, &["add", "fixture.txt"]);
    run_git(root, &["commit", "-qm", "initial source"]);
    let base = run_git(root, &["rev-parse", "HEAD"]);
    let initial = project_specs::compute_diff_fingerprint(root, &base, None).unwrap();

    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("change executable mode");
    let working = project_specs::compute_diff_fingerprint(root, &base, None).unwrap();
    assert_ne!(initial, working);

    run_git(root, &["add", "fixture.txt"]);
    run_git(root, &["commit", "-qm", "change executable mode"]);
    let committed = project_specs::compute_diff_fingerprint(root, &base, Some("HEAD")).unwrap();
    assert_eq!(committed, working);
}

#[cfg(unix)]
#[test]
fn authored_runbook_scope_reads_only_the_registered_spec_path() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().expect("new temporary directory");
    let root = dir.path().join("repository");
    let path = root.join(OPERATIONS_SPEC);
    fs::create_dir_all(path.parent().unwrap()).expect("create spec directory");
    let contents = "## Startup\n\nStart the fixture service.\n";
    fs::write(&path, contents).expect("write authored spec");
    let sections = project_specs::load_authored_spec_sections_for_scope(&root, "runbooks");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].heading, "Startup");

    let other = dir.path().join("other");
    fs::create_dir(&other).expect("create unrelated directory");
    fs::rename(&path, other.join("OPERATIONS.md")).expect("move prose out of repository");
    symlink(other.join("OPERATIONS.md"), &path).expect("link fixture prose");
    assert!(project_specs::load_authored_spec_sections_for_scope(&root, "runbooks").is_empty());

    fs::remove_file(&path).expect("drop fixture symlink");
    fs::remove_dir(path.parent().unwrap()).expect("drop fixture directory");
    symlink(&other, path.parent().unwrap()).expect("link fixture directory");
    assert!(project_specs::load_authored_spec_sections_for_scope(&root, "runbooks").is_empty());
}

// A pending merge has two parents even though HEAD still points to the first.
#[test]
fn materiality_fingerprint_survives_resolved_accepted_merge() {
    let temp = TempDir::new().unwrap();
    let main = temp.path().join("main");
    let topic = temp.path().join("topic");
    fs::create_dir(&main).unwrap();
    run_git(&main, &["init", "-q", "-b", "master"]);
    run_git(&main, &["config", "user.name", "Review Fixture"]);
    run_git(&main, &["config", "user.email", "review@example.invalid"]);
    let spec = BASE_REVIEW_SPECS[0];
    write_file(&main, spec, "original contract\n");
    let original = commit_all(&main, "initial contract");
    run_git(
        &main,
        &["worktree", "add", "-b", "topic", topic.to_str().unwrap()],
    );
    write_file(&main, spec, "accepted contract\n");
    write_file(&main, "accepted.txt", "accepted only\n");
    let accepted = commit_all(&main, "advance accepted base");
    write_file(&topic, spec, "topic contract\n");
    write_file(&topic, "topic.txt", "topic only\n");
    let first = commit_all(&topic, "topic change");
    let fingerprint = |head: Option<&str>| {
        project_specs::compute_diff_fingerprint(&topic, &accepted, head).unwrap()
    };
    let historical = fingerprint(Some(&first));
    let merge = Command::new("git")
        .current_dir(&topic)
        .args(["merge", "--no-commit", "--no-ff", &accepted])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    assert_eq!(
        run_git(&topic, &["diff", "--name-only", "--diff-filter=U"]),
        spec
    );
    assert!(project_specs::compute_diff_fingerprint(&topic, &accepted, None).is_err());
    assert_eq!(fingerprint(Some(&first)), historical);
    write_file(&topic, spec, "accepted contract\ntopic contract\n");
    run_git(&topic, &["add", spec]);
    assert_eq!(fingerprint(Some(&first)), historical);
    let reviewed = fingerprint(None);
    let merged = commit_all(&topic, "combine both contracts");
    assert_eq!(reviewed, fingerprint(Some(&merged)));
    let clean = temp.path().join("clean");
    run_git(
        temp.path(),
        &[
            "clone",
            "--no-local",
            "-b",
            "topic",
            main.to_str().unwrap(),
            clean.to_str().unwrap(),
        ],
    );
    assert_eq!(
        reviewed,
        project_specs::compute_diff_fingerprint(&clean, &accepted, Some("HEAD")).unwrap()
    );
    assert_ne!(
        reviewed,
        project_specs::compute_diff_fingerprint(&topic, &original, None).unwrap()
    );
    write_file(&topic, "topic.txt", "later change\n");
    assert_ne!(reviewed, fingerprint(None));
}
