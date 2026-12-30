//! Integration tests for `#1981` (short-outcome professional duties),
//! `#1982` (outcome-relevant evidence & falsifiers), and `#1983` (standing
//! delivery endpoint progression, `ClosedUnmerged`, and canonical
//! `decapod.outcome-handoff.v1` handoff summaries).

use decapod::core::completion_evidence::{
    COMPLETION_EVIDENCE_SCHEMA_VERSION, CapsuleEvidence, CompletionEvidenceRecord,
    CompletionProofEvidence, RepositoryEvidence, UnresolvedClaim, ValidationEpochEvidence,
    default_record_path,
};
use decapod::core::professional_defaults::{
    DeliveryEndpointKind, DeliveryPhaseStatus, EvidenceApplicability, OUTCOME_HANDOFF_SCHEMA,
    OutcomeHandoffState,
};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn decapod(
    xdg_root: &Path,
    dir: &Path,
    args: &[&str],
    agent: &str,
    password: Option<&str>,
) -> std::process::Output {
    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(dir)
        .args(args)
        .env("XDG_CONFIG_HOME", xdg_root.join(".xdg-cfg"))
        .env("XDG_DATA_HOME", xdg_root.join(".xdg-data"))
        .env("DECAPOD_AGENT_ID", agent)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .env_remove("DECAPOD_SESSION_PASSWORD");
    if let Some(pw) = password {
        cmd.env("DECAPOD_SESSION_PASSWORD", pw);
    }
    cmd.output().expect("run decapod")
}

fn acquire_session(xdg_root: &Path, dir: &Path, agent: &str) -> String {
    let out = decapod(xdg_root, dir, &["session", "acquire"], agent, None);
    assert!(
        out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    stdout
        .lines()
        .find_map(|line| line.strip_prefix("Password: "))
        .unwrap_or_else(|| panic!("missing Password line in session acquire stdout:\n{stdout}"))
        .trim()
        .to_string()
}

fn run_json(xdg_root: &Path, dir: &Path, args: &[&str], agent: &str, pw: Option<&str>) -> Value {
    let out = decapod(xdg_root, dir, args, agent, pw);
    assert!(
        out.status.success(),
        "decapod {:?} failed: stdout={} stderr={}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("json stdout")
}

fn inject_governance_toml(cfg_path: &Path, kv_lines: &str) {
    let existing = fs::read_to_string(cfg_path).expect("read config.toml");
    let updated = if existing.contains("[governance]") {
        existing.replacen("[governance]", &format!("[governance]\n{kv_lines}"), 1)
    } else {
        format!("{existing}\n[governance]\n{kv_lines}\n")
    };
    fs::write(cfg_path, updated).expect("write config.toml");
}

fn setup_repo_with_worktree(
    governance_kv_toml: Option<&str>,
    workflows: bool,
    task_title: &str,
    task_desc: Option<&str>,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    String,
    String,
) {
    let dir = tempdir().expect("repo dir");
    let xdg = tempdir().expect("xdg dir");
    let root = dir.path().to_path_buf();

    git(&root, &["init", "-b", "master"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "user.name", "Test"]);
    fs::create_dir_all(root.join("src")).expect("src dir");
    fs::write(root.join("README.md"), "# Test Repo\n").expect("readme");
    fs::write(root.join("src/lib.rs"), "pub fn ok() -> bool { true }\n").expect("src");
    if workflows {
        fs::create_dir_all(root.join(".github/workflows")).expect("workflows dir");
        fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: ci\non: [pull_request]\n",
        )
        .expect("workflow");
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "initial"]);

    let init_out = decapod(xdg.path(), &root, &["init", "--force"], "agent-main", None);
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    if let Some(cfg) = governance_kv_toml {
        inject_governance_toml(&root.join(".decapod/config.toml"), cfg);
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "decapod init"]);

    let pw = acquire_session(xdg.path(), &root, "agent-main");
    let mut todo_args = vec!["todo", "add", task_title, "--format", "json"];
    if let Some(d) = task_desc {
        todo_args.extend(["--description", d]);
    }
    let added = run_json(xdg.path(), &root, &todo_args, "agent-main", Some(&pw));
    let task_id = added["id"].as_str().expect("todo id").to_string();

    let claim_out = decapod(
        xdg.path(),
        &root,
        &["todo", "claim", "--id", &task_id],
        "agent-main",
        Some(&pw),
    );
    assert!(
        claim_out.status.success(),
        "todo claim failed: {}",
        String::from_utf8_lossy(&claim_out.stderr)
    );

    let branch = format!("agent/agent-main/{task_id}-outcome-delivery");
    let ws = run_json(
        xdg.path(),
        &root,
        &["workspace", "ensure", "--branch", &branch],
        "agent-main",
        Some(&pw),
    );
    let wt_str = ws["worktree_path"]
        .as_str()
        .or_else(|| ws["git"]["worktree_path"].as_str())
        .unwrap_or_else(|| panic!("missing worktree_path in workspace ensure output: {ws}"));
    let wt_path = PathBuf::from(wt_str);
    let wt_pw = acquire_session(xdg.path(), &wt_path, "agent-main");
    (dir, xdg, root, wt_path, task_id, wt_pw)
}

fn satisfy_all_duties(
    xdg_root: &Path,
    wt: &Path,
    pw: &str,
    duties: &[Value],
    cand_sha: &str,
    targ_sha: &str,
) {
    for duty in duties {
        let id = duty["duty_id"].as_str().expect("duty_id");
        let _ = run_json(
            xdg_root,
            wt,
            &[
                "govern",
                "plan",
                "refine-duty",
                "--duty-id",
                id,
                "--disposition",
                "satisfied",
                "--check-executed",
                "--check-passed",
                "--requested-behavior-covered",
                "--observed-execution",
                "--negative-control-verified",
                "--evidence-ref",
                "artifacts/proof/tui-behavior.json",
                "--assertion-count",
                "5",
                "--collected-test-count",
                "3",
                "--subject-commit",
                cand_sha,
                "--target-commit",
                targ_sha,
            ],
            "agent-main",
            Some(pw),
        );
    }
}

fn write_completion_record(
    wt: &Path,
    task_id: &str,
    head_sha: &str,
    base_sha: &str,
    gate_status: &str,
    unresolved: Vec<UnresolvedClaim>,
) -> String {
    let path = default_record_path(wt, task_id).expect("record path");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("record dir");
    }
    let rec = CompletionEvidenceRecord {
        schema_version: COMPLETION_EVIDENCE_SCHEMA_VERSION.to_string(),
        task_id: task_id.to_string(),
        workunit_hash: "sha256:wu-1983".to_string(),
        intent_ref: "plan://outcome-1983".to_string(),
        spec_refs: vec![".decapod/managed/specs/ARCHITECTURE.md".to_string()],
        state_refs: vec![".decapod/governance.json".to_string()],
        proof_plan: vec!["tui_behavior_gate".to_string()],
        proof_results: vec![CompletionProofEvidence {
            gate: "tui_behavior_gate".to_string(),
            status: gate_status.to_string(),
            artifact_ref: Some("artifacts/proof/tui-behavior.json".to_string()),
            artifact: None,
        }],
        capsule: CapsuleEvidence {
            path: format!(".decapod/managed/context/{task_id}.json"),
            capsule_hash: "sha256:cap-1".to_string(),
            policy_hash: "sha256:pol-1".to_string(),
            policy_version: "1".to_string(),
            repo_revision: head_sha.to_string(),
        },
        repository: RepositoryEvidence {
            head_revision: head_sha.to_string(),
            base_revision: Some(base_sha.to_string()),
            changed_paths: vec!["src/lib.rs".to_string()],
            working_tree: vec![],
        },
        validation_epoch: ValidationEpochEvidence {
            epoch_id: "epoch-1".to_string(),
            epoch_hash: "sha256:ep-1".to_string(),
        },
        unresolved_claims: unresolved,
        plan_hash: Some("sha256:plan-1".to_string()),
        evidence_hash: String::new(),
    }
    .with_recomputed_hash()
    .expect("recomputed hash");
    let hash = rec.evidence_hash.clone();
    fs::write(&path, serde_json::to_vec_pretty(&rec).unwrap()).expect("write completion record");
    hash
}

#[test]
fn issue_1981_1982_1983_short_outcome_autonomous_delivery_and_verified_handoff() {
    let (_d, xdg, _root, wt, task_id, pw) = setup_repo_with_worktree(
        Some("standing_pr_merge = true"),
        true,
        "roll the dice on the agy tui ux",
        Some("Improve terminal discoverability and clean empty-state handling"),
    );

    let plan = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "init",
            "--title",
            "AGY TUI UX upgrade",
            "--intent",
            "roll the dice on the agy tui ux",
            "--todo-id",
            &task_id,
            "--original-request",
            "roll the dice on the agy tui ux",
            "--derive-duties",
        ],
        "agent-main",
        Some(&pw),
    );
    let duties = plan["derived_duties"].as_array().expect("derived duties");
    assert!(duties.len() > 5);
    assert_eq!(
        plan["delivery_endpoint"]["endpoint"],
        serde_json::to_value(DeliveryEndpointKind::PullRequestThenMerge).unwrap()
    );

    let cand_sha = git(&wt, &["rev-parse", "HEAD"]);
    let targ_sha = git(&wt, &["rev-parse", "master"]);

    // Unmet duties fail closed in delivery-handoff (failed_work, zero authority grant).
    let unmet_handoff = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "validated",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(unmet_handoff["schema"], OUTCOME_HANDOFF_SCHEMA);
    assert_eq!(
        unmet_handoff["state"],
        serde_json::to_value(OutcomeHandoffState::FailedWork).unwrap()
    );
    assert_eq!(unmet_handoff["blocking_code"], "DUTY_COVERAGE_INCOMPLETE");
    assert_eq!(unmet_handoff["grants_new_authority"], false);

    // Satisfy all derived duties + write bound CompletionEvidenceRecord.
    satisfy_all_duties(xdg.path(), &wt, &pw, duties, &cand_sha, &targ_sha);
    let record_hash =
        write_completion_record(&wt, &task_id, &cand_sha, &targ_sha, "passed", vec![]);

    // Autonomous standing DirectMerge proceeds with zero human followup prompt.
    let advance = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "advance-delivery",
            "--phase-status",
            "validated",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(advance["permitted_to_advance"], true);
    assert_eq!(advance["requires_human_followup_prompt"], false);

    // After observed merge, canonical handoff reports verified_complete backed by evidence_hash.
    let verified = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "merged",
            "--delivered-commit",
            &cand_sha,
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(verified["schema"], OUTCOME_HANDOFF_SCHEMA);
    assert_eq!(
        verified["state"],
        serde_json::to_value(OutcomeHandoffState::VerifiedComplete).unwrap()
    );
    assert_eq!(
        verified["evidence_applicability"],
        serde_json::to_value(EvidenceApplicability::Current).unwrap()
    );
    assert_eq!(verified["historical_receipts_preserved"], true);
    assert_eq!(verified["grants_new_authority"], false);
    assert_eq!(verified["completion_evidence_hash"], record_hash);
    assert!(verified["actionable_human_request"].is_null());
    let links = verified["verified_evidence_links"]
        .as_array()
        .expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["claim_id"], "tui_behavior_gate");
    assert_eq!(links[0]["evidence_hash"], record_hash);
}

#[test]
fn issue_1983_closed_unmerged_and_all_truthful_handoff_states_with_fresh_invalidation() {
    let (_d, xdg, _root, wt, task_id, pw) = setup_repo_with_worktree(
        Some("require_human_pr_review = true\nstanding_pr_merge = true"),
        true,
        "roll the dice on the agy tui ux",
        Some("Accepted human review takes precedence over standing PR delegation"),
    );

    let plan = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "init",
            "--title",
            "AGY TUI PR handoff",
            "--intent",
            "roll the dice on the agy tui ux",
            "--todo-id",
            &task_id,
            "--original-request",
            "roll the dice ghp_topsecret999 Bearer eyJjwtsecret DECAPOD_SESSION_PASSWORD=supersecret",
            "--derive-duties",
        ],
        "agent-main",
        Some(&pw),
    );
    let duties = plan["derived_duties"].as_array().expect("duties");
    let cand_sha = git(&wt, &["rev-parse", "HEAD"]);
    let targ_sha = git(&wt, &["rev-parse", "master"]);
    satisfy_all_duties(xdg.path(), &wt, &pw, duties, &cand_sha, &targ_sha);
    let record_hash =
        write_completion_record(&wt, &task_id, &cand_sha, &targ_sha, "passed", vec![]);

    // 1. ClosedUnmerged fails closed in advance-delivery and delivery-handoff.
    let closed_adv = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "advance-delivery",
            "--phase-status",
            "closed-unmerged",
            "--pr-number",
            "88",
            "--operation-id",
            "op-pr-88",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(closed_adv["terminal_reached"], false);
    assert_eq!(closed_adv["permitted_to_advance"], false);
    assert_eq!(
        closed_adv["status"],
        serde_json::to_value(DeliveryPhaseStatus::ClosedUnmerged).unwrap()
    );
    assert_eq!(closed_adv["blocking_code"], "PR_CLOSED_UNMERGED");
    assert_eq!(closed_adv["must_query_remote_first"], true);

    let closed_handoff = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "closed-unmerged",
            "--pr-number",
            "88",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        closed_handoff["state"],
        serde_json::to_value(OutcomeHandoffState::FailedWork).unwrap()
    );
    assert_eq!(closed_handoff["blocking_code"], "PR_CLOSED_UNMERGED");

    // 2. Default PR workflow without merge delegation -> blocked_authority_or_environment with ONE actionable human request.
    let human_gate = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "pr-opened",
            "--pr-number",
            "88",
            "--pr-url",
            "https://github.com/DecapodLabs/decapod/pull/88",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        human_gate["state"],
        serde_json::to_value(OutcomeHandoffState::BlockedAuthorityOrEnvironment).unwrap()
    );
    assert_eq!(human_gate["blocking_code"], "MERGE_DELEGATION_NOT_GRANTED");
    assert_eq!(human_gate["grants_new_authority"], false);
    assert!(
        human_gate["actionable_human_request"]["missing_decision"]
            .as_str()
            .unwrap()
            .contains("PR #88")
    );

    // Secret redaction check on governing_request_summary.
    let serialized = serde_json::to_string(&human_gate).unwrap();
    assert!(!serialized.contains("ghp_topsecret999"));
    assert!(!serialized.contains("eyJjwtsecret"));
    assert!(!serialized.contains("supersecret"));

    // 3. Pending external work (`queued-for-merge`).
    let pending = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "queued-for-merge",
            "--pr-number",
            "88",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        pending["state"],
        serde_json::to_value(OutcomeHandoffState::PendingExternalWork).unwrap()
    );
    assert!(pending["actionable_human_request"].is_null());

    // 4. UnknownEffect (`unknown-pending-readback`), Cancelled, BudgetOrHostTerminated.
    let unknown = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "unknown-pending-readback",
            "--operation-id",
            "op-unknown-1",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        unknown["state"],
        serde_json::to_value(OutcomeHandoffState::UnknownEffect).unwrap()
    );
    assert_eq!(unknown["blocking_code"], "REMOTE_OUTCOME_UNKNOWN");

    let cancelled = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "cancelled",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        cancelled["state"],
        serde_json::to_value(OutcomeHandoffState::Cancelled).unwrap()
    );

    let host_stop = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "validated",
            "--budget-or-host-terminated",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        host_stop["state"],
        serde_json::to_value(OutcomeHandoffState::BudgetOrHostTerminated).unwrap()
    );

    // 5. Fresh inspection invalidates stale target / revoked authority while preserving historical receipt hash!
    let stale_target = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "merged",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            "deadbeef00000000000000000000000000000000",
            "--full-validation-passed",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        stale_target["state"],
        serde_json::to_value(OutcomeHandoffState::FailedWork).unwrap()
    );
    assert_eq!(
        stale_target["evidence_applicability"],
        serde_json::to_value(EvidenceApplicability::StaleTarget).unwrap()
    );
    assert_eq!(stale_target["historical_receipts_preserved"], true);
    assert_eq!(stale_target["completion_evidence_hash"], record_hash);

    let revoked = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "merged",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
            "--authority-revoked",
        ],
        "agent-main",
        Some(&pw),
    );
    assert_eq!(
        revoked["state"],
        serde_json::to_value(OutcomeHandoffState::BlockedAuthorityOrEnvironment).unwrap()
    );
    assert_eq!(
        revoked["evidence_applicability"],
        serde_json::to_value(EvidenceApplicability::RevokedAuthority).unwrap()
    );
    assert_eq!(revoked["historical_receipts_preserved"], true);
    assert!(revoked["actionable_human_request"].is_object());

    // 6. Cold replacement observer (different agent ID, no active authoring lease) can read delivery-handoff read-only.
    let cold_pw = acquire_session(xdg.path(), &wt, "agent-observer");
    let cold_view = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "pr-opened",
            "--pr-number",
            "88",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-observer",
        Some(&cold_pw),
    );
    assert_eq!(cold_view["schema"], OUTCOME_HANDOFF_SCHEMA);
    assert_eq!(cold_view["grants_new_authority"], false);

    // 7. Unresolved claims inside CompletionEvidenceRecord block verified_complete cleanly.
    write_completion_record(
        &wt,
        &task_id,
        &cand_sha,
        &targ_sha,
        "passed",
        vec![UnresolvedClaim {
            kind: "open_claim".to_string(),
            text: "Unverified keyboard focus path".to_string(),
        }],
    );
    let unresolved_view = run_json(
        xdg.path(),
        &wt,
        &[
            "govern",
            "plan",
            "delivery-handoff",
            "--task-id",
            &task_id,
            "--phase-status",
            "merged",
            "--validated-candidate-commit",
            &cand_sha,
            "--current-candidate-commit",
            &cand_sha,
            "--validated-target-commit",
            &targ_sha,
            "--current-target-commit",
            &targ_sha,
            "--full-validation-passed",
        ],
        "agent-observer",
        Some(&cold_pw),
    );
    assert_eq!(
        unresolved_view["state"],
        serde_json::to_value(OutcomeHandoffState::FailedWork).unwrap()
    );
    assert_eq!(
        unresolved_view["blocking_code"],
        "COMPLETION_EVIDENCE_UNRESOLVED"
    );
}
