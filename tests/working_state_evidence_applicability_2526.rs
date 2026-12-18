//! End-to-end conformance suite for DecapodLabs/decapod#2526:
//! Preserve evidence applicability and operation identity across pre-commit
//! working-state changes, cross-session uncertain-acknowledgment recovery,
//! and applicability controls for previously observed checks (reusing #1727,
//! #1730, #1052, #2031, #2145, #2523 without any additional runtime or host hook).

use decapod::core::action_admission::{
    ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionRequest, ActionClass, ActionEffectObservation,
    AdmissionVerdict, AgentCompletionClaim, BoundaryPolicy, BoundaryQualification,
    ConfinedExecutionSpec, EnforcementMode, ExecutedActionSnapshot, HostEnforcementProfile,
    HostObservedEffect, KernelCustodyContext, NonceReplayLedger, ObservedEffectStatus,
    ReconciliationStatus, admit_action, admit_action_authoritative, compute_execution_spec_digest,
    compute_kernel_workspace_effect_digest, execute_admitted_action_confined,
    reconcile_action_effect, reconcile_action_effect_authoritative,
};
use decapod::core::completion_evidence::{self, WorkingTreeEntry};
use decapod::core::governance_document::{GOVERNANCE_PATH, GovernanceDocument};
use decapod::core::obligation_ledger::{
    CurrentDependencyRevision, DependencyProofBinding, DependentProofRecord, InvalidationReason,
    evaluate_dependent_proof_invalidation,
};
use decapod::core::observability_projections::{
    CurrentApplicability, HistoricalValidity, OverallReadinessVerdict, ValidationPlanQuery,
    capture_observation_with, enumerate_live_workspace_inventory, project_validation_plan,
    read_source_anchor, verify_anchor_freshness,
};
use decapod::core::validate::ValidationReceipt;
use decapod::core::validation_epoch::ValidationEpochMetadata;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

fn sha_hex(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn scrub_env(cmd: &mut Command, home: &Path, xdg: &Path) {
    let remove_keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for k in remove_keys {
        cmd.env_remove(k);
    }
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg.join("config"))
        .env("XDG_DATA_HOME", xdg.join("data"))
        .env("XDG_STATE_HOME", xdg.join("state"))
        .env("XDG_CACHE_HOME", xdg.join("cache"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .env("DECAPOD_VALIDATE_SKIP_TOOLING_GATES", "1");
}

fn git(dir: &Path, home: &Path, xdg: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, home, xdg);
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Applicability Fixture",
            "-c",
            "user.email=applicability@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn decapod_cmd(
    cwd: &Path,
    home: &Path,
    xdg: &Path,
    agent: &str,
    password: Option<&str>,
    args: &[&str],
) -> Output {
    let bin = fs::canonicalize(env!("CARGO_BIN_EXE_decapod")).expect("resolve decapod binary");
    let mut cmd = Command::new(bin);
    scrub_env(&mut cmd, home, xdg);
    cmd.current_dir(cwd)
        .env("DECAPOD_AGENT_ID", agent)
        .args(args);
    if let Some(pw) = password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.output().expect("run decapod")
}

fn ok_json(out: Output, label: &str) -> Value {
    assert!(
        out.status.success(),
        "{label} failed:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{label} invalid json ({e}):\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn acquire_session(cwd: &Path, home: &Path, xdg: &Path, agent: &str) -> (String, String) {
    let out = decapod_cmd(cwd, home, xdg, agent, None, &["session", "acquire"]);
    assert!(
        out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let token = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Token: ").map(|s| s.trim().to_string()))
        .expect("token in session acquire output");
    let pw = stdout
        .lines()
        .find_map(|line| {
            line.strip_prefix("Password: ")
                .map(|s| s.trim().to_string())
        })
        .expect("password in session acquire output");
    (token, pw)
}

fn make_validation_receipt(
    head_sha: &str,
    status: &str,
    pass_count: u32,
    fail_count: u32,
) -> ValidationReceipt {
    let epoch = ValidationEpochMetadata {
        schema_version: "1.0.0".to_string(),
        epoch_id: "ep_2526".to_string(),
        evaluator_identity: "decapod:0.194.1".to_string(),
        evaluator_set_hash: "sha256:eval-2526".to_string(),
        constitution_version: "0.194.1".to_string(),
        constitution_hash: "sha256:const-2526".to_string(),
        validation_profile: "default".to_string(),
        validation_profile_hash: "sha256:prof-2526".to_string(),
        proof_rubric: "default".to_string(),
        proof_rubric_hash: "sha256:rub-2526".to_string(),
        generated_specs_manifest_hash: "sha256:man-2526".to_string(),
        generated_specs_fingerprint: "sha256:fp-2526".to_string(),
        material_hashes: BTreeMap::new(),
    };
    ValidationReceipt {
        schema_version: "1.0.0".to_string(),
        kind: "validation_receipt".to_string(),
        decapod_release: "0.194.1".to_string(),
        git_revision: head_sha.to_string(),
        repo_signal_fingerprint: "sha256:sig-2526".to_string(),
        trajectory_run_id: Some("run_2526".to_string()),
        trajectory_artifact_hash: Some("sha256:traj-2526".to_string()),
        validation_epoch: epoch,
        status: status.to_string(),
        pass_count,
        fail_count,
        warn_count: 0,
        elapsed_ms: 17,
        drift_findings: vec![],
        temporary_artifacts_cleaned: 0,
        failures: if fail_count > 0 {
            Some(vec!["required_check_failed".to_string()])
        } else {
            Some(vec![])
        },
        warnings: Some(vec![]),
        gate_timings: None,
        parallelism: Some(1),
        ci_prediction: None,
        receipt_hash: String::new(),
    }
    .with_recomputed_hash()
    .unwrap()
}

fn init_worktree_fixture() -> (
    TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    String,
    String,
    String,
) {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = temp.path().join("home");
    let xdg = temp.path().join("xdg");
    let repo = temp.path().join("repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&xdg).unwrap();
    fs::create_dir_all(&repo).unwrap();

    git(&repo, &home, &xdg, &["init", "-b", "master"]);
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::create_dir_all(repo.join("docs")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn rate() -> u32 { 10 }\n").unwrap();
    fs::write(repo.join("docs/notes.txt"), "initial note\n").unwrap();
    git(&repo, &home, &xdg, &["add", "-A"]);
    git(&repo, &home, &xdg, &["commit", "-m", "initial commit"]);

    let init = decapod_cmd(
        &repo,
        &home,
        &xdg,
        "agent-2526-s1",
        None,
        &[
            "init",
            "--force",
            "--no-container-workspaces",
            "--security-profile",
            "host_mediated",
        ],
    );
    assert!(
        init.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    git(&repo, &home, &xdg, &["add", "-A"]);
    git(&repo, &home, &xdg, &["commit", "-m", "decapod init"]);

    let (tok_s1, pw_s1) = acquire_session(&repo, &home, &xdg, "agent-2526-s1");
    let added = ok_json(
        decapod_cmd(
            &repo,
            &home,
            &xdg,
            "agent-2526-s1",
            Some(&pw_s1),
            &[
                "todo",
                "--format",
                "json",
                "add",
                "Preserve working-state applicability",
                "--scope",
                r#"paths:["src/lib.rs"]"#,
            ],
        ),
        "todo add",
    );
    let task_id = added["id"].as_str().expect("task_id").to_string();
    let _ = ok_json(
        decapod_cmd(
            &repo,
            &home,
            &xdg,
            "agent-2526-s1",
            Some(&pw_s1),
            &["todo", "--format", "json", "claim", "--id", &task_id],
        ),
        "todo claim",
    );
    let branch = format!("agent/agent-2526-s1/{task_id}-working-state-2526");
    let ensured = ok_json(
        decapod_cmd(
            &repo,
            &home,
            &xdg,
            "agent-2526-s1",
            Some(&pw_s1),
            &["workspace", "ensure", "--branch", &branch],
        ),
        "workspace ensure",
    );
    let wt = fs::canonicalize(PathBuf::from(
        ensured["worktree_path"].as_str().expect("worktree_path"),
    ))
    .expect("canonicalize worktree");
    let repo = fs::canonicalize(&repo).expect("canonicalize repo");
    (temp, home, xdg, repo, wt, task_id, tok_s1, pw_s1)
}

fn write_receipt_to_gov(wt: &Path, receipt: &ValidationReceipt) {
    let gov_path = wt.join(GOVERNANCE_PATH);
    let mut doc: GovernanceDocument = serde_json::from_str(&fs::read_to_string(&gov_path).unwrap())
        .expect("parse governance.json");
    doc.sections.insert(
        "validation".to_string(),
        serde_json::to_value(receipt).unwrap(),
    );
    fs::write(&gov_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
}

#[test]
fn issue_2526_working_state_changes_at_unchanged_head_and_applicability_controls() {
    let (_tmp, home, xdg, _repo, wt, _task_id, _tok_s1, _pw_s1) = init_worktree_fixture();

    // Commit clean baseline state A in worktree and record a valid passing receipt for state A.
    git(&wt, &home, &xdg, &["add", "-A"]);
    git(&wt, &home, &xdg, &["commit", "-m", "state A baseline"]);
    let head_a = git(&wt, &home, &xdg, &["rev-parse", "HEAD"]);
    let tree_a = git(&wt, &home, &xdg, &["rev-parse", "HEAD^{tree}"]);

    let receipt_a = make_validation_receipt(&head_a, "ok", 6, 0);
    write_receipt_to_gov(&wt, &receipt_a);
    git(&wt, &home, &xdg, &["add", GOVERNANCE_PATH]);
    git(&wt, &home, &xdg, &["commit", "-m", "record receipt A"]);
    // Re-bind receipt to this exact clean commit so HEAD matches receipt cleanly.
    let clean_head = git(&wt, &home, &xdg, &["rev-parse", "HEAD"]);
    let clean_receipt = make_validation_receipt(&clean_head, "ok", 6, 0);
    write_receipt_to_gov(&wt, &clean_receipt);

    // Capture immutable observation snapshot & source anchor on state A before edits.
    let (snap_a, _) = capture_observation_with(&wt, |_, _| Ok(())).expect("snapshot A");
    let anchor_a =
        read_source_anchor(&wt, &snap_a, "src/lib.rs", 1, 10, 4096).expect("read anchor A");
    assert!(!verify_anchor_freshness(&wt, &anchor_a).unwrap().stale);

    // -----------------------------------------------------------------------
    // 1. Working state A -> relevant unstaged edit produces B while HEAD is
    //    UNCHANGED: old receipt CANNOT establish current completion for B!
    // -----------------------------------------------------------------------
    fs::write(wt.join("src/lib.rs"), "pub fn rate() -> u32 { 25 }\n").unwrap();
    assert_eq!(
        clean_head,
        git(&wt, &home, &xdg, &["rev-parse", "HEAD"]),
        "HEAD remains unchanged across pre-commit edit A -> B"
    );
    let anchor_b = verify_anchor_freshness(&wt, &anchor_a).unwrap();
    assert!(
        anchor_b.stale,
        "source anchor must immediately detect relevant working-state edit A -> B at unchanged HEAD"
    );
    let proj_b = project_validation_plan(&wt, &ValidationPlanQuery::default())
        .expect("project validation plan on dirty B");
    assert_ne!(proj_b.overall_readiness, OverallReadinessVerdict::Ready);
    assert!(
        proj_b
            .blockers
            .iter()
            .any(|b| b == "DIRTY_WORKTREE_INVALIDATES_RECEIPT"),
        "dirty working tree B must block readiness with DIRTY_WORKTREE_INVALIDATES_RECEIPT: {:?}",
        proj_b.blockers
    );
    // Actual execution / historical validity vs current applicability remain explicitly distinct!
    assert_eq!(
        proj_b.applicable_receipt.historical_validity,
        HistoricalValidity::ValidOnImmutableSubject,
        "historical receipt validity remains preserved on its original subject"
    );
    assert_eq!(
        proj_b.applicable_receipt.current_applicability,
        CurrentApplicability::DirtyWorktree,
        "dirty working state B must mark current applicability DirtyWorktree"
    );
    // Fresh independent observation of working state B establishes a fresh anchor for B
    // while state A's anchor remains stale!
    let (snap_b_fresh, _) = capture_observation_with(&wt, |_, _| Ok(())).expect("snapshot B");
    let anchor_b_fresh =
        read_source_anchor(&wt, &snap_b_fresh, "src/lib.rs", 1, 10, 4096).expect("read anchor B");
    assert!(!verify_anchor_freshness(&wt, &anchor_b_fresh).unwrap().stale);
    assert!(verify_anchor_freshness(&wt, &anchor_a).unwrap().stale);

    // Also exercise ordinary supported read-only CLI surface `decapod observe workspace --format json`.
    let obs_ws = ok_json(
        decapod_cmd(
            &wt,
            &home,
            &xdg,
            "agent-2526-s1",
            None,
            &["observe", "workspace", "--format", "json"],
        ),
        "decapod observe workspace",
    );
    assert!(
        obs_ws["inventory"]["total_observed"].as_u64().unwrap_or(0) >= 1,
        "ordinary CLI observe workspace must report pre-commit modified file: {obs_ws}"
    );

    // -----------------------------------------------------------------------
    // 2. Staged vs unstaged split (`MM`) at unchanged HEAD:
    //    Stage state B into Git index (`git add src/lib.rs`), then restore disk
    //    working bytes back to state A! Git index now holds B while disk holds A.
    //    `completion_evidence::capture_working_tree_entries` MUST distinguish
    //    staged vs unstaged index content (`git_status` + `index_sha256`)!
    // -----------------------------------------------------------------------
    let wt_entries_a = completion_evidence::capture_working_tree_entries(&wt, Path::new(""))
        .expect("capture working tree entries for unstaged B");
    git(&wt, &home, &xdg, &["add", "src/lib.rs"]);
    let (snap_staged_b, _) =
        capture_observation_with(&wt, |_, _| Ok(())).expect("snapshot staged B");
    assert_ne!(
        snap_a.git_index_sha256, snap_staged_b.git_index_sha256,
        "staging src/lib.rs must change observed git_index_sha256"
    );
    // Now restore working-tree bytes on disk back to A while index STILL holds B (`MM`)!
    fs::write(wt.join("src/lib.rs"), "pub fn rate() -> u32 { 10 }\n").unwrap();
    let wt_entries_mm = completion_evidence::capture_working_tree_entries(&wt, Path::new(""))
        .expect("capture working tree entries for MM split");
    let lib_entry_mm: &WorkingTreeEntry = wt_entries_mm
        .iter()
        .find(|e| e.path == "src/lib.rs")
        .expect("src/lib.rs present in MM working tree entries");
    assert_eq!(
        lib_entry_mm.git_status.as_deref(),
        Some("MM"),
        "staged B + working A must record exact git_status=MM: {lib_entry_mm:?}"
    );
    assert_eq!(
        lib_entry_mm.index_sha256.as_deref(),
        Some(sha_hex(b"pub fn rate() -> u32 { 25 }\n").as_str()),
        "staged index blob digest must bind staged B separately from working-tree disk bytes A: {lib_entry_mm:?}"
    );
    assert_eq!(
        lib_entry_mm.sha256.as_deref(),
        Some(sha_hex(b"pub fn rate() -> u32 { 10 }\n").as_str()),
    );
    assert_ne!(
        wt_entries_a, wt_entries_mm,
        "staged-vs-unstaged MM state must never equal unstaged-only state"
    );

    // -----------------------------------------------------------------------
    // 3. Changed-and-restored state (`git reset HEAD -- src/lib.rs` back to A)
    //    + unrelated-scope permitted edit (`docs/notes.txt`)
    // -----------------------------------------------------------------------
    git(&wt, &home, &xdg, &["reset", "HEAD", "--", "src/lib.rs"]);
    let restored_anchor = verify_anchor_freshness(&wt, &anchor_a).unwrap();
    assert!(
        !restored_anchor.stale,
        "restoring src/lib.rs to exact state A bytes + clean index restores anchor freshness"
    );
    // Unrelated-scope edit: `src/lib.rs` anchor remains fresh while workspace inventory
    // explicitly discloses `docs/notes.txt` as dirty!
    fs::write(wt.join("docs/notes.txt"), "unrelated permitted note\n").unwrap();
    assert!(!verify_anchor_freshness(&wt, &anchor_a).unwrap().stale);
    let inv_unrelated = enumerate_live_workspace_inventory(&wt, &snap_a.snapshot_id, 0, 64);
    assert!(
        inv_unrelated
            .entries
            .iter()
            .any(|e| e.path == "docs/notes.txt"),
        "workspace inventory must disclose unrelated dirty file honestly"
    );
    fs::write(wt.join("docs/notes.txt"), "initial note\n").unwrap();

    // -----------------------------------------------------------------------
    // 4. Applicability controls on IDENTICAL software candidates (same HEAD/tree)
    //    with different check histories, false success, missing suite, changed
    //    test dependency, changed oracle, and replaced/repeated attempt controls!
    // -----------------------------------------------------------------------
    let head_ctrl = git(&wt, &home, &xdg, &["rev-parse", "HEAD"]);
    let tree_ctrl = git(&wt, &home, &xdg, &["rev-parse", "HEAD^{tree}"]);
    let _ = (&head_a, &tree_a);

    // Control A: Tampered "false success" (`status: "ok"`, altered pass_count without re-hash).
    let mut false_success = make_validation_receipt(&head_ctrl, "ok", 6, 0);
    false_success.pass_count = 999; // invalidates receipt_hash!
    write_receipt_to_gov(&wt, &false_success);
    let proj_tampered = project_validation_plan(&wt, &ValidationPlanQuery::default())
        .expect("project tampered receipt");
    assert!(
        proj_tampered
            .blockers
            .iter()
            .any(|b| b == "FORGED_VALIDATION_RECEIPT"),
        "tampered false-success receipt must fail closed: {:?}",
        proj_tampered.blockers
    );
    assert_eq!(
        proj_tampered.applicable_receipt.historical_validity,
        HistoricalValidity::Tampered
    );
    assert_eq!(
        proj_tampered.applicable_receipt.current_applicability,
        CurrentApplicability::Tampered
    );
    assert_ne!(
        proj_tampered.overall_readiness,
        OverallReadinessVerdict::Ready
    );

    // Control B: Failed historical check on identical candidate keeps HistoricalValidity::Failed
    //            and blocks readiness; missing suite (`observed_assertion_count = Some(0)`)
    //            blocks readiness with ZERO_ASSERTION_SUITE!
    let failed_receipt = make_validation_receipt(&head_ctrl, "fail", 5, 1);
    write_receipt_to_gov(&wt, &failed_receipt);
    let proj_failed = project_validation_plan(
        &wt,
        &ValidationPlanQuery {
            observed_assertion_count: Some(0),
            ..Default::default()
        },
    )
    .expect("project failed + zero assertion suite");
    assert!(
        proj_failed
            .blockers
            .iter()
            .any(|b| b == "VALIDATION_RECEIPT_FAILED")
    );
    assert!(
        proj_failed
            .blockers
            .iter()
            .any(|b| b == "ZERO_ASSERTION_SUITE")
    );
    assert_eq!(
        proj_failed.applicable_receipt.historical_validity,
        HistoricalValidity::Failed
    );
    assert_eq!(
        proj_failed.applicable_receipt.current_applicability,
        CurrentApplicability::Failed
    );
    // Confirm identical software candidate (HEAD & tree unchanged across history comparisons).
    assert_eq!(head_ctrl, git(&wt, &home, &xdg, &["rev-parse", "HEAD"]));
    assert_eq!(
        tree_ctrl,
        git(&wt, &home, &xdg, &["rev-parse", "HEAD^{tree}"])
    );

    // Control C: Same working tree with changed test dependency & changed oracle / replaced attempt:
    //            old receipt cannot establish current credit while historical pass stays preserved!
    let proof_attempt_1 = DependentProofRecord {
        proof_id: "proof-working-state-attempt-1".into(),
        obligation_id: "ob-rate-check".into(),
        task_id: "task-2526".into(),
        candidate_revision: head_ctrl.clone(),
        passed: true,
        evidence_ref: "receipt://state-a/attempt-1".into(),
        dependency_bindings: vec![
            DependencyProofBinding {
                dependency_id: "dep:test-harness".into(),
                bound_revision: "harness-v1".into(),
                bound_digest: "sha256:harness-v1".into(),
            },
            DependencyProofBinding {
                dependency_id: "oracle:rate-criterion".into(),
                bound_revision: "oracle-v1".into(),
                bound_digest: "sha256:oracle-v1".into(),
            },
        ],
        historical_preserved: true,
    };
    let changed_dep_and_oracle = vec![
        CurrentDependencyRevision {
            dependency_id: "dep:test-harness".into(),
            current_revision: "harness-v2".into(),
            current_digest: "sha256:harness-v2".into(),
            change_reason: Some(InvalidationReason::DependencyRevisionChanged),
            upstream_satisfied: true,
        },
        CurrentDependencyRevision {
            dependency_id: "oracle:rate-criterion".into(),
            current_revision: "oracle-v2".into(),
            current_digest: "sha256:oracle-v2".into(),
            change_reason: Some(InvalidationReason::ContractOrSpecRevised),
            upstream_satisfied: true,
        },
    ];
    // Repeating the same old receipt twice cannot earn credit either!
    let inv = evaluate_dependent_proof_invalidation(
        &head_ctrl,
        &BTreeMap::new(),
        &changed_dep_and_oracle,
        &[],
        &[proof_attempt_1.clone(), proof_attempt_1],
    );
    assert!(inv.readiness_blocked);
    assert!(inv.still_applicable_proofs.is_empty());
    assert!(
        inv.falsely_green_refused
            .contains(&"proof-working-state-attempt-1".to_string())
    );
    assert!(
        inv.invalidated_proofs
            .iter()
            .any(|p| p.preserved_historical_evidence_ref == "receipt://state-a/attempt-1"),
        "historical validity reference must remain immutably preserved"
    );
}

#[test]
fn issue_2526_cross_session_operation_continuation_reconciles_before_retry_and_distinguishes_profiles()
 {
    let (_tmp, home, xdg, repo, wt, task_id, tok_s1, pw_s1) = init_worktree_fixture();
    let data_root = repo.join(".decapod/data");
    let now_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("unix epoch")
        .as_secs();
    let custody =
        decapod::core::todo::capture_execution_custody(&data_root, &task_id, "agent-2526-s1")
            .expect("capture execution custody");
    let custody_gen = custody["lease_generation"]
        .as_u64()
        .expect("lease_generation");
    let intent_rev = custody["intent_anchor"]
        .as_str()
        .expect("intent_anchor")
        .to_string();
    let obl_rev = format!(
        "task-rev:{}",
        custody["revision"].as_i64().expect("task revision")
    );

    // -----------------------------------------------------------------------
    // 1. Session 1 admits a mediated workspace write operation, executes the
    //    confined write (persisting KernelExecutionWitness on disk/DB), and
    //    suffers an uncertain acknowledgment before reconciling!
    // -----------------------------------------------------------------------
    let ctx_s1 = KernelCustodyContext {
        project_root: wt.clone(),
        store_root: data_root.clone(),
        agent_id: "agent-2526-s1".to_string(),
        active_session_token: Some(tok_s1.clone()),
        task_id: Some(task_id.clone()),
        now_epoch,
    };
    let target_rel = "src/lib.rs";
    let new_content = "pub fn rate() -> u32 { 42 }\n";
    let spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: target_rel.to_string(),
        content_utf8: new_content.to_string(),
    };
    let arg_digest = compute_execution_spec_digest(&spec);
    let op_id = "op-2526-cross-session-attempt-1".to_string();
    let nonce = "nonce-2526-attempt-1".to_string();

    let host_mediated_profile = HostEnforcementProfile {
        profile_id: "host_mediated_workspace_wrapper".to_string(),
        interception_boundary: "host-owned-wrapper-process".to_string(),
        controlled_by: "host_wrapper".to_string(),
        agent_can_disable_or_replace: false,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Enforced,
        mediated_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
            ActionClass::VcsMutation,
        ]),
    };

    let (org_id, repo_id) = decapod::core::action_admission::derive_kernel_repo_identity(&wt);
    let wt_id = decapod::core::action_admission::derive_kernel_worktree_id(&wt);

    let req_s1 = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id: org_id.clone(),
        repo_id: repo_id.clone(),
        principal_id: "agent-2526-s1".to_string(),
        session_id: tok_s1.clone(),
        worktree_id: wt_id.clone(),
        custody_generation: custody_gen,
        intent_revision: intent_rev.clone(),
        obligation_revision: obl_rev.clone(),
        operation_id: op_id.clone(),
        stated_purpose: "Apply mediated edit to src/lib.rs".to_string(),
        tool_name: "write_file".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: wt.clone(),
        target_resources: vec![target_rel.to_string()],
        secret_ref_ids: vec![],
        normalized_argument_digest: arg_digest.clone(),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from([format!("task:{task_id}")]),
        taint_labels: BTreeSet::new(),
        nonce: nonce.clone(),
        host_profile: host_mediated_profile.clone(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };

    let empty_env = BTreeMap::new();
    let decision_s1 = admit_action_authoritative(&ctx_s1, &req_s1, &empty_env)
        .expect("authoritative admission in Session 1");
    assert_eq!(
        decision_s1.verdict,
        AdmissionVerdict::Allow,
        "expected Allow in Session 1: {decision_s1:?}"
    );
    let admitted_digest = decision_s1
        .admitted_digest
        .clone()
        .expect("admitted_digest");

    // Replaying the same single-use admission nonce before reconciliation is refused
    // (cannot silently mint a second independent admission!).
    let replay_admit =
        admit_action_authoritative(&ctx_s1, &req_s1, &empty_env).expect("replay admission check");
    assert_eq!(replay_admit.verdict, AdmissionVerdict::Deny);

    // Execute confined write -> effect lands on disk & causal witness persists, then
    // Session 1 drops before reconciling (uncertain acknowledgment!).
    let witness = execute_admitted_action_confined(&ctx_s1, &req_s1, &spec, None)
        .expect("execute confined workspace write");
    assert_eq!(
        fs::read_to_string(wt.join(target_rel)).unwrap(),
        new_content
    );

    // -----------------------------------------------------------------------
    // 2. Session 2 (independent session) inspects status via ordinary CLI
    //    `decapod action status`, observes actual persisted effect before any
    //    retry, and verifies late previous-attempt / wrong-session / revoked
    //    custody / wrong-scope negative controls!
    // -----------------------------------------------------------------------
    let (tok_s2, pw_s2) = acquire_session(&wt, &home, &xdg, "agent-2526-s2");
    let action_status = ok_json(
        decapod_cmd(
            &wt,
            &home,
            &xdg,
            "agent-2526-s2",
            Some(&pw_s2),
            &["action", "status", "--format", "json"],
        ),
        "session 2 decapod action status",
    );
    assert_eq!(
        action_status["readiness"]["enforcement_profile"],
        "host_mediated"
    );

    // Independent kernel readback confirms actual observed effect on disk before retry.
    let readback = compute_kernel_workspace_effect_digest(
        &wt,
        &[target_rel.to_string()],
        ActionClass::WorkspaceWrite,
    )
    .expect("independent readback");
    assert_eq!(readback.effect_digest, witness.post_effect_digest);

    let obs_s1 = ActionEffectObservation {
        decision: decision_s1.clone(),
        executed_action: ExecutedActionSnapshot {
            operation_id: op_id.clone(),
            action_class: ActionClass::WorkspaceWrite,
            executed_cwd: wt.clone(),
            executed_targets: vec![target_rel.to_string()],
            executed_argument_digest: arg_digest.clone(),
            executed_custody_generation: decision_s1.custody_generation,
            executed_intent_revision: decision_s1.intent_revision.clone(),
            executed_obligation_revision: decision_s1.obligation_revision.clone(),
            executed_at_epoch: witness.executed_at_epoch,
            executed_via_profile: host_mediated_profile.clone(),
        },
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "Applied mediated write to src/lib.rs".to_string(),
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "decapod-kernel-witness".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(0),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            observed_at_epoch: witness.executed_at_epoch,
        },
    };

    // Wrong-session reconciliation (Session 2 trying to claim credit for Session 1's
    // unowned single-use admission token without matching session custody) MUST be refused!
    let ctx_s2 = KernelCustodyContext {
        project_root: wt.clone(),
        store_root: data_root.clone(),
        agent_id: "agent-2526-s2".to_string(),
        active_session_token: Some(tok_s2.clone()),
        task_id: Some(task_id.clone()),
        now_epoch,
    };
    let wrong_session_rec = reconcile_action_effect_authoritative(&ctx_s2, &req_s1, &obs_s1, None)
        .expect("wrong session reconcile returns structured denial");
    assert!(
        !wrong_session_rec.governed_ready,
        "foreign session without custody must not claim credit for Session 1's admission: {wrong_session_rec:?}"
    );
    assert_eq!(
        wrong_session_rec.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // Authoritative reconciliation under original custody context succeeds cleanly once,
    // and replaying reconciliation a second time is rejected atomically (no double-credit!).
    let reconciled = reconcile_action_effect_authoritative(&ctx_s1, &req_s1, &obs_s1, None)
        .expect("authoritative reconcile");
    assert!(
        reconciled.governed_ready,
        "expected GovernedVerified on exact reconciled effect: {reconciled:?}"
    );
    assert_eq!(
        reconciled.reconciliation_status,
        ReconciliationStatus::GovernedVerified
    );
    assert_eq!(
        reconciled.provenance.boundary_qualification,
        BoundaryQualification::ObservedHostMediated
    );
    assert_eq!(reconciled.operation_id, op_id);
    assert_eq!(
        reconciled.admitted_digest.as_deref(),
        Some(admitted_digest.as_str())
    );
    assert_eq!(
        reconciled.observed_effect_digest.as_deref(),
        Some(witness.post_effect_digest.as_str())
    );

    let duplicate_reconcile =
        reconcile_action_effect_authoritative(&ctx_s1, &req_s1, &obs_s1, None)
            .expect("duplicate reconcile returns structured refusal");
    assert!(!duplicate_reconcile.governed_ready);
    assert_eq!(
        duplicate_reconcile.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // -----------------------------------------------------------------------
    // 3. Negative controls: late previous-attempt evidence, revoked/expired
    //    custody, wrong scope, and Cooperative vs Enforced profile distinction!
    // -----------------------------------------------------------------------
    let active_gen = custody_gen + 1;
    let base_policy = BoundaryPolicy {
        policy_version: "policy-2526-v1".to_string(),
        org_id: org_id.clone(),
        repo_id: repo_id.clone(),
        trusted_workspace_root: wt.clone(),
        allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
        protected_subpaths: BTreeSet::from([".decapod/config.toml".to_string()]),
        allowed_action_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
        ]),
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts: BTreeSet::new(),
        active_principal_id: "agent-2526-s1".to_string(),
        active_session_id: tok_s1.clone(),
        active_worktree_id: wt_id.clone(),
        active_custody_generation: active_gen,
        custody_revoked: false,
        accepted_intent_revision: intent_rev.clone(),
        accepted_obligation_revision: obl_rev.clone(),
        authoritative_now_epoch: 1_800_000_000,
        admission_ttl_secs: 300,
        require_mandatory_enforcement: true,
        forge_protection_enforced: false,
        delegation_ceiling: None,
        policy_source_is_agent_editable: false,
    };

    let mut req_gen2 = req_s1.clone();
    req_gen2.custody_generation = active_gen;
    req_gen2.nonce = "nonce-2526-gen2".to_string();
    req_gen2.operation_id = "op-2526-attempt-2".to_string();
    let mut ledger = NonceReplayLedger::new();
    let dec_gen2 = admit_action(&req_gen2, &base_policy, &mut ledger, &empty_env);
    assert_eq!(dec_gen2.verdict, AdmissionVerdict::Allow);

    let make_obs = |profile: HostEnforcementProfile,
                    exec_gen: u64,
                    exec_epoch: u64,
                    exec_target: &str| ActionEffectObservation {
        decision: dec_gen2.clone(),
        executed_action: ExecutedActionSnapshot {
            operation_id: req_gen2.operation_id.clone(),
            action_class: ActionClass::WorkspaceWrite,
            executed_cwd: wt.clone(),
            executed_targets: vec![exec_target.to_string()],
            executed_argument_digest: arg_digest.clone(),
            executed_custody_generation: exec_gen,
            executed_intent_revision: req_gen2.intent_revision.clone(),
            executed_obligation_revision: req_gen2.obligation_revision.clone(),
            executed_at_epoch: exec_epoch,
            executed_via_profile: profile,
        },
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "Attempt 2 edit".to_string(),
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "independent-host-observer".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(0),
            observed_effect_digest: Some(witness.post_effect_digest.clone()),
            observed_at_epoch: exec_epoch,
        },
    };

    // (a) Late previous-attempt evidence (custody_generation < active_gen) -> refused!
    let late_attempt = reconcile_action_effect(
        &req_gen2,
        &base_policy,
        &make_obs(
            host_mediated_profile.clone(),
            custody_gen,
            1_800_000_010,
            target_rel,
        ),
    );
    assert!(!late_attempt.governed_ready);
    assert_eq!(
        late_attempt.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // (b) Revoked custody -> refused!
    let mut revoked_policy = base_policy.clone();
    revoked_policy.custody_revoked = true;
    let revoked_rec = reconcile_action_effect(
        &req_gen2,
        &revoked_policy,
        &make_obs(
            host_mediated_profile.clone(),
            active_gen,
            1_800_000_010,
            target_rel,
        ),
    );
    assert!(!revoked_rec.governed_ready);
    assert_eq!(
        revoked_rec.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // (c) Expired admission TTL -> refused!
    let expired_rec = reconcile_action_effect(
        &req_gen2,
        &base_policy,
        &make_obs(
            host_mediated_profile.clone(),
            active_gen,
            1_800_000_999,
            target_rel,
        ),
    );
    assert!(!expired_rec.governed_ready);
    assert_eq!(
        expired_rec.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // (d) Wrong scope (mutated target outside admitted target) -> refused!
    let wrong_scope_rec = reconcile_action_effect(
        &req_gen2,
        &base_policy,
        &make_obs(
            host_mediated_profile.clone(),
            active_gen,
            1_800_000_010,
            "docs/notes.txt",
        ),
    );
    assert!(!wrong_scope_rec.governed_ready);
    assert_eq!(
        wrong_scope_rec.reconciliation_status,
        ReconciliationStatus::PostAdmissionMutation
    );

    // (e) Cooperative vs independently mediated profile distinction:
    //     Cooperative profile returns CooperativeOnly (`governed_ready == false`),
    //     while Enforced host_mediated profile with independent observer returns GovernedVerified!
    let cooperative_profile = HostEnforcementProfile {
        profile_id: "host_cli_hook_adapter".to_string(),
        interception_boundary: "harness-pretool-hook".to_string(),
        controlled_by: "agent_harness".to_string(),
        agent_can_disable_or_replace: true,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Cooperative,
        mediated_classes: BTreeSet::from([ActionClass::ReadOnly, ActionClass::WorkspaceWrite]),
    };
    let coop_rec = reconcile_action_effect(
        &req_gen2,
        &base_policy,
        &make_obs(cooperative_profile, active_gen, 1_800_000_010, target_rel),
    );
    assert!(!coop_rec.governed_ready);
    assert_eq!(
        coop_rec.reconciliation_status,
        ReconciliationStatus::CooperativeOnly
    );

    let enforced_rec = reconcile_action_effect(
        &req_gen2,
        &base_policy,
        &make_obs(host_mediated_profile, active_gen, 1_800_000_010, target_rel),
    );
    assert!(enforced_rec.governed_ready);
    assert_eq!(
        enforced_rec.reconciliation_status,
        ReconciliationStatus::GovernedVerified
    );
    let _ = pw_s1;
}
