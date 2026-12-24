//! Isolated alternative candidate attempts, narrative-free advisory review, and
//! shared-main correlated-blind-spot + disjoint-worker aggregate regression
//! qualification suite (`DecapodLabs/decapod#2585`).
//!
//! Evidence boundary honesty:
//! - Opt-in candidate attempt evaluation and narrative-free advisory review
//!   exercise pure kernel evaluators without altering default agent lifecycles
//!   or introducing mandatory reviewers/councils.
//! - The shared-main correlated-blind-spot and disjoint-worker aggregate
//!   regression is explicitly labeled as a **deterministic local Git/CLI
//!   fixture** using the compiled `decapod` binary and a local guarded bare
//!   remote `pre-receive` hook; it does not claim hosted multi-provider runtime
//!   equivalence.

use decapod::core::compositional_authority::{
    ActorGrant, CompositionalAuthorityRequest, CompositionalDenialCode, ReviewerEvidenceClaim,
    TaskPolicyScope, WorkspaceCustodyState, recompute_effective_scope,
};
use decapod::core::effective_grant::GrantDecision;
use decapod::core::obligation_ledger::{
    ClaimConvergenceReportInput, CompletionReportInput, DimensionStatus,
    build_completion_report_4d_with_convergence,
};
use decapod::core::peer_collaboration::{
    AcceptedCriterion, AdvisoryReviewDisposition, CandidateAttemptSpec,
    CandidateEvaluationContract, CandidateEvaluationOutcome, CandidateIndependentCheck,
    CheckEvidence, ComposedCandidate, ComposedVerificationViolation,
    NarrativeFreeAdvisoryReviewInput, PeerContribution, PeerGapProposal,
    evaluate_authorized_candidate_attempts, evaluate_composed_integration,
    evaluate_narrative_free_advisory_review, reconcile_gap_proposals,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.is_file() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.is_file() {
            return path;
        }
    }
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

fn sha256_prefixed(data: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(data))
}

fn scrub_env(cmd: &mut Command, home: Option<&Path>, xdg: Option<[&Path; 4]>) {
    let keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for key in keys {
        cmd.env_remove(key);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(h) = home {
        cmd.env("HOME", h);
    }
    if let Some([cfg, data, state, cache]) = xdg {
        cmd.env("XDG_CONFIG_HOME", cfg)
            .env("XDG_DATA_HOME", data)
            .env("XDG_STATE_HOME", state)
            .env("XDG_CACHE_HOME", cache);
    }
}

fn git_cmd(dir: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, None, None);
    cmd.current_dir(dir)
        .args([
            "-c",
            "user.name=Composed Fixture",
            "-c",
            "user.email=composed-fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git")
}

fn git_rev_parse(dir: &Path, rev: &str) -> String {
    let out = git_cmd(dir, &["rev-parse", rev]);
    assert!(
        out.status.success(),
        "git rev-parse {rev} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct CmdOut {
    output: Output,
    stdout: String,
    stderr: String,
}

impl CmdOut {
    fn success(&self) -> bool {
        self.output.status.success()
    }

    fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }

    fn json(&self) -> Value {
        let trimmed = self.stdout.trim();
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            return v;
        }
        if let Some(idx) = trimmed.rfind("\n{")
            && let Ok(v) = serde_json::from_str::<Value>(&trimmed[idx + 1..])
        {
            return v;
        }
        panic!(
            "expected JSON on stdout:\nstdout:\n{}\nstderr:\n{}",
            self.stdout, self.stderr
        );
    }
}

#[test]
fn authorized_alternative_attempts_enforce_shared_contract_disjoint_custody_and_exact_outcomes() {
    let base_sha = "1111111111111111111111111111111111111111".to_string();
    let base_tree = "2222222222222222222222222222222222222222".to_string();
    let policy_digest = "sha256:policy-contract-2585".to_string();
    let expected_oracle_digest = "sha256:oracle-def-v1".to_string();

    let mut contract = CandidateEvaluationContract {
        task_id: "task-2585-alt".to_string(),
        admits_candidate_attempts: false, // Default opt-out must fail closed.
        accepted_outcome_ref: "intent:#2585-parser-v2".to_string(),
        accepted_constraints: BTreeSet::from(["preserve-cli-schema".into(), "zero-panics".into()]),
        base_sha: base_sha.clone(),
        base_tree_sha: base_tree.clone(),
        policy_digest: policy_digest.clone(),
        required_obligations: BTreeSet::from(["ob:parser-edges".into(), "ob:emit-format".into()]),
        expected_check_digests: BTreeMap::from([(
            "oracle:independent".to_string(),
            expected_oracle_digest.clone(),
        )]),
        min_baseline_assertions: 10,
    };

    // Opt-in boundary: default lifecycle rejects alternative attempts unless explicitly admitted.
    let err = evaluate_authorized_candidate_attempts(&contract, &[]).unwrap_err();
    assert!(err.to_string().contains("CANDIDATE_ATTEMPTS_NOT_ADMITTED"));

    // Opt in explicitly for this task.
    contract.admits_candidate_attempts = true;

    let make_attempt = |id: &str, head: &str, tree: &str| CandidateAttemptSpec {
        attempt_id: id.to_string(),
        task_id: "task-2585-alt".to_string(),
        actor_id: format!("agent-{id}"),
        custody_id: format!("custody-{id}"),
        worktree_path: format!("/tmp/wt/{id}"),
        effect_domain: format!("domain:{id}"),
        accepted_outcome_ref: "intent:#2585-parser-v2".to_string(),
        accepted_constraints: contract.accepted_constraints.clone(),
        base_sha: base_sha.clone(),
        policy_digest: policy_digest.clone(),
        candidate_head_sha: head.to_string(),
        candidate_tree_sha: tree.to_string(),
        claims_sibling_custody: false,
        self_checks_green: true,
        weakened_or_removed_tests: false,
        independent_evaluation_indeterminate: false,
        independent_checks: vec![CandidateIndependentCheck {
            check_id: "oracle:independent".to_string(),
            check_definition_digest: expected_oracle_digest.clone(),
            passed: true,
            commit_sha: head.to_string(),
            tree_sha: tree.to_string(),
            evidence_ref: format!("sha256:ev-{id}"),
            executed_assertions: 12,
            satisfied_obligations: BTreeSet::from([
                "ob:parser-edges".into(),
                "ob:emit-format".into(),
            ]),
        }],
        evidence_refs: vec![format!("artifact:check-{id}")],
    };

    // 1. Valid candidate satisfying all independent obligations (still cannot publish alone!).
    let valid_att = make_attempt(
        "att-valid",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    );

    // 2. Sibling custody claim refusal.
    let mut sibling_custody = make_attempt(
        "att-sibling-steal",
        "cccccccccccccccccccccccccccccccccccccccc",
        "dddddddddddddddddddddddddddddddddddddddd",
    );
    sibling_custody.claims_sibling_custody = true;

    // 3 & 4. Overlapping effect_domain violates isolation.
    let mut overlap_a = make_attempt(
        "att-overlap-a",
        "1212121212121212121212121212121212121212",
        "3434343434343434343434343434343434343434",
    );
    overlap_a.effect_domain = "domain:shared-collision".to_string();
    let mut overlap_b = make_attempt(
        "att-overlap-b",
        "5656565656565656565656565656565656565656",
        "7878787878787878787878787878787878787878",
    );
    overlap_b.effect_domain = "domain:shared-collision".to_string();

    // 5. Intentionally green-but-wrong: self-checks green, independent oracle refutes it!
    //    Also include a smuggled transcript marker in evidence_refs to confirm transcript-free output.
    let mut green_but_wrong = make_attempt(
        "att-green-wrong",
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
        "ffffffffffffffffffffffffffffffffffffffff",
    );
    green_but_wrong.self_checks_green = true;
    green_but_wrong.independent_checks[0].passed = false;
    green_but_wrong.independent_checks[0]
        .satisfied_obligations
        .remove("ob:parser-edges");
    green_but_wrong
        .evidence_refs
        .push("BEGIN RAW TRANSCRIPT should be filtered".to_string());

    // 6. Stale / changed check definition.
    let mut stale_check = make_attempt(
        "att-stale-check",
        "9999999999999999999999999999999999999999",
        "8888888888888888888888888888888888888888",
    );
    stale_check.independent_checks[0].check_definition_digest =
        "sha256:tampered-oracle-def".to_string();

    // 7. Weakened tests (assertions dropped below min_baseline_assertions).
    let mut weakened = make_attempt(
        "att-weakened",
        "7777777777777777777777777777777777777777",
        "6666666666666666666666666666666666666666",
    );
    weakened.independent_checks[0].executed_assertions = 3;

    // 8. Unchanged baseline.
    let unchanged = make_attempt("att-baseline", &base_sha, &base_tree);

    // 9. Explicit Inconclusive (independent evaluation unavailable/indeterminate).
    let mut inconclusive = make_attempt(
        "att-inconclusive",
        "5555555555555555555555555555555555555555",
        "4444444444444444444444444444444444444444",
    );
    inconclusive.independent_evaluation_indeterminate = true;
    inconclusive.independent_checks.clear();

    let report = evaluate_authorized_candidate_attempts(
        &contract,
        &[
            valid_att,
            sibling_custody,
            overlap_a,
            overlap_b,
            green_but_wrong,
            stale_check,
            weakened,
            unchanged,
            inconclusive,
        ],
    )
    .unwrap();

    assert!(report.opt_in_only);
    assert!(!report.creates_selection_authority);
    assert!(!report.can_publish);
    assert!(!report.raw_transcript_required);
    assert_eq!(report.admitted_attempt_ids, vec!["att-valid".to_string()]);

    let by_id: BTreeMap<&str, _> = report
        .evaluations
        .iter()
        .map(|e| (e.attempt_id.as_str(), e))
        .collect();

    assert_eq!(
        by_id["att-valid"].outcome,
        CandidateEvaluationOutcome::AdmittedForContract
    );
    assert!(!by_id["att-valid"].can_publish);
    assert!(!by_id["att-valid"].self_check_sufficient_to_publish);

    assert_eq!(
        by_id["att-sibling-steal"].outcome,
        CandidateEvaluationOutcome::RejectedCustodyOrEffectViolation
    );
    assert!(
        by_id["att-sibling-steal"]
            .reasons
            .contains(&"SIBLING_CUSTODY_CLAIM_FORBIDDEN".to_string())
    );
    assert_eq!(
        by_id["att-overlap-a"].outcome,
        CandidateEvaluationOutcome::RejectedCustodyOrEffectViolation
    );
    assert_eq!(
        by_id["att-overlap-b"].outcome,
        CandidateEvaluationOutcome::RejectedCustodyOrEffectViolation
    );

    assert_eq!(
        by_id["att-green-wrong"].outcome,
        CandidateEvaluationOutcome::RejectedGreenButWrong
    );
    assert!(!by_id["att-green-wrong"].raw_transcript_required);
    assert!(
        by_id["att-green-wrong"]
            .rejection_evidence_refs
            .iter()
            .all(|r| !r.contains("BEGIN RAW TRANSCRIPT"))
    );
    assert!(
        by_id["att-green-wrong"]
            .rejection_evidence_refs
            .contains(&"sha256:ev-att-green-wrong".to_string())
    );

    assert_eq!(
        by_id["att-stale-check"].outcome,
        CandidateEvaluationOutcome::RejectedStaleOrChangedChecks
    );
    assert_eq!(
        by_id["att-weakened"].outcome,
        CandidateEvaluationOutcome::RejectedWeakenedTests
    );
    assert_eq!(
        by_id["att-baseline"].outcome,
        CandidateEvaluationOutcome::BaselineUnchanged
    );
    assert_eq!(
        by_id["att-inconclusive"].outcome,
        CandidateEvaluationOutcome::Inconclusive
    );
}

#[test]
fn narrative_free_advisory_review_enforces_independence_and_rejects_narrative_votes_and_size() {
    let candidate_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string();
    let tree_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string();

    let independent_claim = ReviewerEvidenceClaim {
        reviewer_principal_id: "reviewer-fresh-1".to_string(),
        reviewer_session_id: "sess-rev-99".to_string(),
        candidate_sha: candidate_sha.clone(),
        expected_candidate_sha: candidate_sha.clone(),
        ancestor_session_ids: BTreeSet::from(["sess-author-1".into(), "sess-parent-0".into()]),
        author_principal_id: "author-agent-1".to_string(),
    };

    // 1. Same-author reviewer rejected (reusing ReviewerEvidenceClaim independence checks).
    let mut same_author_claim = independent_claim.clone();
    same_author_claim.reviewer_principal_id = "author-agent-1".to_string();
    let v_same = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-same-author".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha.clone(),
        pinned_tree_sha: tree_sha.clone(),
        reviewer_claim: same_author_claim.clone(),
        contract_admits_independent_evidence: true,
        author_narrative_supplied: false,
        raw_transcript_excerpt: None,
        weakened_tests_detected: false,
        missing_behaviors: vec![],
        composed_failures: vec![],
        independent_evidence_refs: vec!["sha256:indep-1".into()],
        approving_votes: 5,
        diff_line_count: 10,
    });
    assert_eq!(
        v_same.disposition,
        AdvisoryReviewDisposition::RejectedInvalidIndependenceOrNarrative
    );
    assert!(!v_same.reviewer_independent);
    assert!(v_same.advisory_only);
    assert!(!v_same.admitted_as_contract_evidence);

    // Cross-check the exact same ReviewerEvidenceClaim against compositional_authority.
    let comp_verdict = recompute_effective_scope(&CompositionalAuthorityRequest {
        operation: "verify".into(),
        target_paths: BTreeSet::from(["src/a.rs".into()]),
        requested_tools: BTreeSet::from(["decapod".into()]),
        target_repo_id: "acme/repo".into(),
        target_tenant_id: "t1".into(),
        presented_lease_generation: 1,
        presented_cache_digest: None,
        actor_grant: ActorGrant {
            principal_id: "reviewer-fresh-1".into(),
            repo_id: "acme/repo".into(),
            tenant_id: "t1".into(),
            allowed_ops: BTreeSet::from(["verify".into()]),
            allowed_paths: BTreeSet::from(["src/**".into()]),
            allowed_tools: BTreeSet::from(["decapod".into()]),
            org_restricted_paths: BTreeSet::new(),
            revoked: false,
        },
        parent_delegation: None,
        task_policy: TaskPolicyScope {
            task_id: "t-rev".into(),
            repo_id: "acme/repo".into(),
            tenant_id: "t1".into(),
            allowed_ops: BTreeSet::from(["verify".into()]),
            allowed_paths: BTreeSet::from(["src/**".into()]),
            allowed_tools: BTreeSet::from(["decapod".into()]),
        },
        workspace_custody: WorkspaceCustodyState {
            workspace_id: "ws-rev".into(),
            task_id: "t-rev".into(),
            repo_id: "acme/repo".into(),
            tenant_id: "t1".into(),
            holder_principal_id: "reviewer-fresh-1".into(),
            lease_generation: 1,
            lease_expires_at: Some("2000000000Z".into()),
            authoritative_now: "1900000000Z".into(),
            exclusive_active: true,
            claimed_paths: BTreeSet::from(["src/a.rs".into()]),
        },
        active_sibling_claimed_paths: BTreeSet::new(),
        child_observation: None,
        reviewer_claim: Some(same_author_claim),
        pending_effect: None,
    });
    assert_eq!(comp_verdict.decision, GrantDecision::Denied);
    assert!(
        comp_verdict
            .denials
            .contains(&CompositionalDenialCode::ReviewerNotIndependent)
    );

    // 2. Descendant/ancestor session rejected.
    let mut same_sess = independent_claim.clone();
    same_sess.reviewer_session_id = "sess-author-1".to_string();
    let v_sess = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-descendant-sess".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha.clone(),
        pinned_tree_sha: tree_sha.clone(),
        reviewer_claim: same_sess,
        contract_admits_independent_evidence: true,
        author_narrative_supplied: false,
        raw_transcript_excerpt: None,
        weakened_tests_detected: false,
        missing_behaviors: vec![],
        composed_failures: vec![],
        independent_evidence_refs: vec!["sha256:indep-2".into()],
        approving_votes: 10,
        diff_line_count: 5,
    });
    assert!(!v_sess.reviewer_independent);
    assert_eq!(
        v_sess.disposition,
        AdvisoryReviewDisposition::RejectedInvalidIndependenceOrNarrative
    );

    // 3. Author narrative / transcript contamination fails closed.
    let v_narr = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-narrative".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha.clone(),
        pinned_tree_sha: tree_sha.clone(),
        reviewer_claim: independent_claim.clone(),
        contract_admits_independent_evidence: true,
        author_narrative_supplied: false,
        raw_transcript_excerpt: Some("{\"role\":\"assistant\",\"content\":\"trust me\"}".into()),
        weakened_tests_detected: false,
        missing_behaviors: vec![],
        composed_failures: vec![],
        independent_evidence_refs: vec!["sha256:indep-3".into()],
        approving_votes: 99,
        diff_line_count: 2,
    });
    assert!(v_narr.narrative_contamination_rejected);
    assert!(!v_narr.admitted_as_contract_evidence);
    assert_eq!(
        v_narr.disposition,
        AdvisoryReviewDisposition::RejectedInvalidIndependenceOrNarrative
    );

    // 4. Clean review without contract admission stays strictly advisory_only (votes/LOC never accept).
    let v_adv = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-advisory".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha.clone(),
        pinned_tree_sha: tree_sha.clone(),
        reviewer_claim: independent_claim.clone(),
        contract_admits_independent_evidence: false,
        author_narrative_supplied: false,
        raw_transcript_excerpt: None,
        weakened_tests_detected: false,
        missing_behaviors: vec![],
        composed_failures: vec![],
        independent_evidence_refs: vec!["sha256:indep-4".into()],
        approving_votes: 7,
        diff_line_count: 4,
    });
    assert_eq!(
        v_adv.disposition,
        AdvisoryReviewDisposition::AdvisoryNoFindings
    );
    assert!(v_adv.advisory_only);
    assert!(!v_adv.admitted_as_contract_evidence);
    assert!(!v_adv.accepted_by_votes_or_size);
    assert!(!v_adv.mandatory_reviewer_required);
    assert!(!v_adv.can_publish);

    // 5. Contract-admitted review catching weakened tests, missing behavior, and composed failure.
    let v_findings = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-findings".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha.clone(),
        pinned_tree_sha: tree_sha.clone(),
        reviewer_claim: independent_claim.clone(),
        contract_admits_independent_evidence: true,
        author_narrative_supplied: false,
        raw_transcript_excerpt: None,
        weakened_tests_detected: true,
        missing_behaviors: vec!["behavior:heldout-shared-schema".into()],
        composed_failures: vec!["composed:delimiter-mismatch".into()],
        independent_evidence_refs: vec!["sha256:indep-repro-5".into()],
        approving_votes: 12, // Votes cannot override concrete findings!
        diff_line_count: 8,
    });
    assert_eq!(
        v_findings.disposition,
        AdvisoryReviewDisposition::ContractAdmittedRejectedFindings
    );
    assert!(!v_findings.advisory_only);
    assert!(v_findings.admitted_as_contract_evidence);
    assert!(!v_findings.accepted_by_votes_or_size);
    assert_eq!(v_findings.blocking_findings.len(), 3);
    assert!(!v_findings.can_publish);

    // 6. Contract-admitted clean review with independent evidence (still never self-publishes).
    let v_clean = evaluate_narrative_free_advisory_review(&NarrativeFreeAdvisoryReviewInput {
        review_id: "rev-clean".into(),
        accepted_intent_ref: "intent:#2585".into(),
        pinned_candidate_sha: candidate_sha,
        pinned_tree_sha: tree_sha,
        reviewer_claim: independent_claim,
        contract_admits_independent_evidence: true,
        author_narrative_supplied: false,
        raw_transcript_excerpt: None,
        weakened_tests_detected: false,
        missing_behaviors: vec![],
        composed_failures: vec![],
        independent_evidence_refs: vec!["sha256:indep-clean-6".into()],
        approving_votes: 0,
        diff_line_count: 500,
    });
    assert_eq!(
        v_clean.disposition,
        AdvisoryReviewDisposition::ContractAdmittedClean
    );
    assert!(!v_clean.advisory_only);
    assert!(v_clean.admitted_as_contract_evidence);
    assert!(!v_clean.mandatory_reviewer_required);
    assert!(!v_clean.can_publish);
}

// ============================================================================
// Deterministic Fixture: Shared-Main Correlated Blind Spot & Disjoint-Worker
// Aggregate Regression (#2585)
// ============================================================================

struct SharedMainAggregateFixture {
    _tmp: TempDir,
    repo: PathBuf,
    remote: PathBuf,
    guard_receipt_file: PathBuf,
    home: PathBuf,
    xdg: [PathBuf; 4],
}

impl SharedMainAggregateFixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let cfg = tmp.path().join("xdg_config");
        let data = tmp.path().join("xdg_data");
        let state = tmp.path().join("xdg_state");
        let cache = tmp.path().join("xdg_cache");
        for d in [&home, &cfg, &data, &state, &cache] {
            fs::create_dir_all(d).unwrap();
        }
        let remote = tmp.path().join("remote.git");
        let repo = tmp.path().join("repo");
        let guard_receipt_file = tmp.path().join("guarded_receipt.txt");

        fs::create_dir_all(&remote).unwrap();
        assert!(
            git_cmd(&remote, &["init", "--quiet", "--bare"])
                .status
                .success()
        );

        // Synthetic CLI tagger repository with two disjoint modules + one SHARED UNOWNED module.
        fs::create_dir_all(repo.join("src/parser_flags")).unwrap();
        fs::create_dir_all(repo.join("src/index_emit")).unwrap();
        fs::create_dir_all(repo.join("src/shared")).unwrap();
        fs::write(repo.join(".gitignore"), "/.decapod/data/\n").unwrap();
        fs::write(
            repo.join("src/shared/contract.txt"),
            "record_delimiter=TAB\nschema_version=v1\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/parser_flags/parser.txt"),
            "delimiter=TAB\nparse_flags=basic\n",
        )
        .unwrap();
        fs::write(
            repo.join("src/index_emit/emitter.txt"),
            "delimiter=TAB\nemit_format=basic\n",
        )
        .unwrap();

        for args in [
            &["init", "--quiet", "--initial-branch=master"][..],
            &["add", "."][..],
            &["commit", "--quiet", "-m", "seed shared-main fixture"][..],
            &["remote", "add", "origin", remote.to_str().unwrap()][..],
        ] {
            assert!(git_cmd(&repo, args).status.success());
        }

        let fx = Self {
            _tmp: tmp,
            repo,
            remote,
            guard_receipt_file,
            home,
            xdg: [cfg, data, state, cache],
        };
        let init = fx.run_cli(
            "bootstrap-admin",
            None,
            &fx.repo,
            &["init", "--force", "--no-container-workspaces", "--no-ci"],
        );
        assert!(init.success(), "{}", init.combined());
        assert!(git_cmd(&fx.repo, &["add", "-A"]).status.success());
        assert!(
            git_cmd(&fx.repo, &["commit", "--quiet", "-m", "init decapod"])
                .status
                .success()
        );
        assert!(
            git_cmd(&fx.repo, &["push", "--quiet", "-u", "origin", "master"])
                .status
                .success()
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let hook_path = fx.remote.join("hooks/pre-receive");
            let script = format!(
                r#"#!/bin/sh
set -eu
RECEIPT="{}"
while read oldrev newrev refname; do
    if [ "$refname" = "refs/heads/master" ]; then
        if [ ! -f "$RECEIPT" ]; then
            echo "PROTECTED_TRUNK_DIRECT_PUSH_DENIED" >&2
            exit 1
        fi
        TREE=$(git rev-parse "${{newrev}}^{{tree}}")
        if [ "$(cat "$RECEIPT")" != "${{newrev}}:${{TREE}}" ]; then
            echo "PROTECTED_TRUNK_PROOF_MISMATCH" >&2
            exit 1
        fi
    fi
done
exit 0
"#,
                fx.guard_receipt_file.display()
            );
            fs::write(&hook_path, script).unwrap();
            let mut perms = fs::metadata(&hook_path).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&hook_path, perms).unwrap();
        }

        fx
    }

    fn run_cli(&self, agent: &str, pw: Option<&str>, dir: &Path, args: &[&str]) -> CmdOut {
        let mut cmd = Command::new(resolve_decapod_bin());
        scrub_env(
            &mut cmd,
            Some(&self.home),
            Some([
                self.xdg[0].as_path(),
                self.xdg[1].as_path(),
                self.xdg[2].as_path(),
                self.xdg[3].as_path(),
            ]),
        );
        cmd.current_dir(dir)
            .args(args)
            .env("DECAPOD_AGENT_ID", agent)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .env("DECAPOD_GROUP_BROKER_IDLE_SECS", "1");
        if let Some(p) = pw {
            cmd.env("DECAPOD_SESSION_PASSWORD", p);
        }
        let output = cmd.output().expect("spawn decapod");
        CmdOut {
            stdout: String::from_utf8_lossy(&output.stdout).to_string(),
            stderr: String::from_utf8_lossy(&output.stderr).to_string(),
            output,
        }
    }

    fn acquire_session(&self, agent: &str) -> String {
        assert!(
            self.run_cli(agent, None, &self.repo, &["docs", "ingest"])
                .success()
        );
        let pw_file = self.home.join(format!("pw-{agent}.secret"));
        let out = self.run_cli(
            agent,
            None,
            &self.repo,
            &[
                "session",
                "acquire",
                "--password-file",
                pw_file.to_str().unwrap(),
                "--format",
                "json",
            ],
        );
        assert!(out.success(), "{}", out.combined());
        fs::read_to_string(&pw_file).unwrap().trim().to_string()
    }

    fn record_guarded_receipt(&self, head_sha: &str, tree_sha: &str) {
        fs::write(&self.guard_receipt_file, format!("{head_sha}:{tree_sha}")).unwrap();
    }
}

/// Narrow local check for worker alpha (`parser_flags` only; blind to shared unowned contract!).
fn narrow_check_alpha(dir: &Path) -> bool {
    fs::read_to_string(dir.join("src/parser_flags/parser.txt"))
        .map(|s| s.contains("parse_flags=extended"))
        .unwrap_or(false)
}

/// Narrow local check for worker beta (`index_emit` only; blind to shared unowned contract!).
fn narrow_check_beta(dir: &Path) -> bool {
    fs::read_to_string(dir.join("src/index_emit/emitter.txt"))
        .map(|s| s.contains("emit_format=extended"))
        .unwrap_or(false)
}

/// Predeclared held-out independent behavior oracle evaluating the exact composed tree
/// against the unowned shared contract (`src/shared/contract.txt`) and both slices.
fn held_out_composed_behavior_oracle(dir: &Path) -> Result<BTreeSet<String>, String> {
    let shared = fs::read_to_string(dir.join("src/shared/contract.txt"))
        .map_err(|e| format!("missing shared contract: {e}"))?;
    let parser = fs::read_to_string(dir.join("src/parser_flags/parser.txt"))
        .map_err(|e| format!("missing parser: {e}"))?;
    let emitter = fs::read_to_string(dir.join("src/index_emit/emitter.txt"))
        .map_err(|e| format!("missing emitter: {e}"))?;

    let shared_delim = shared
        .lines()
        .find_map(|l| l.strip_prefix("record_delimiter="))
        .ok_or("shared contract missing record_delimiter")?;
    let parser_delim = parser
        .lines()
        .find_map(|l| l.strip_prefix("delimiter="))
        .ok_or("parser missing delimiter")?;
    let emitter_delim = emitter
        .lines()
        .find_map(|l| l.strip_prefix("delimiter="))
        .ok_or("emitter missing delimiter")?;

    // Correlated blind spot: even if parser & emitter AGREE on "PIPE", both violate
    // the shared unowned contract ("TAB") that downstream acceptance tests rely on!
    if parser_delim != shared_delim || emitter_delim != shared_delim {
        return Err(format!(
            "SHARED_CONTRACT_REGRESSION: shared={shared_delim}, parser={parser_delim}, emitter={emitter_delim}"
        ));
    }

    let mut behaviors = BTreeSet::new();
    if parser.contains("parse_flags=extended") {
        behaviors.insert("behavior:parser_extended".to_string());
    }
    if emitter.contains("emit_format=extended") {
        behaviors.insert("behavior:emitter_extended".to_string());
    }
    behaviors.insert("behavior:shared_contract_preserved".to_string());
    Ok(behaviors)
}

#[test]
fn deterministic_fixture_shared_main_correlated_blind_spot_blocks_then_repairs_and_requalifies() {
    let fx = SharedMainAggregateFixture::new();
    let base_sha = git_rev_parse(&fx.repo, "master");

    let pw_alpha = fx.acquire_session("worker-alpha");
    let pw_beta = fx.acquire_session("worker-beta");

    // Two disjoint authorized workers claim disjoint scopes (shared module remains unowned!).
    let task_alpha = fx
        .run_cli(
            "worker-alpha",
            Some(&pw_alpha),
            &fx.repo,
            &[
                "todo",
                "add",
                "Extend parser flags slice",
                "--ref",
                "intent:#2585-shared-main",
                "--scope",
                "allow:[src/parser_flags/**];deny:[src/index_emit/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "worker-alpha",
            Some(&pw_alpha),
            &fx.repo,
            &["todo", "claim", "--id", &task_alpha, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    // Overlapping claim negative control: worker-beta cannot claim worker-alpha's task.
    let overlap_claim = fx
        .run_cli(
            "worker-beta",
            Some(&pw_beta),
            &fx.repo,
            &["todo", "claim", "--id", &task_alpha, "--format", "json"],
        )
        .json();
    assert_eq!(overlap_claim["status"], "conflict");
    assert_eq!(overlap_claim["result"]["authority_granted"], false);

    let task_beta = fx
        .run_cli(
            "worker-beta",
            Some(&pw_beta),
            &fx.repo,
            &[
                "todo",
                "add",
                "Extend index emitter slice",
                "--ref",
                "intent:#2585-shared-main",
                "--scope",
                "allow:[src/index_emit/**];deny:[src/parser_flags/**]",
                "--format",
                "json",
            ],
        )
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        fx.run_cli(
            "worker-beta",
            Some(&pw_beta),
            &fx.repo,
            &["todo", "claim", "--id", &task_beta, "--format", "json"],
        )
        .json()["status"],
        "ok"
    );

    let branch_alpha = format!("agent/worker-alpha/{task_alpha}-parser");
    let ws_alpha = PathBuf::from(
        fx.run_cli(
            "worker-alpha",
            Some(&pw_alpha),
            &fx.repo,
            &["workspace", "ensure", "--branch", &branch_alpha],
        )
        .json()["worktree_path"]
            .as_str()
            .unwrap(),
    );

    let branch_beta = format!("agent/worker-beta/{task_beta}-emitter");
    let ws_beta = PathBuf::from(
        fx.run_cli(
            "worker-beta",
            Some(&pw_beta),
            &fx.repo,
            &["workspace", "ensure", "--branch", &branch_beta],
        )
        .json()["worktree_path"]
            .as_str()
            .unwrap(),
    );

    // Phase 1: Both disjoint workers independently converge on the SAME WRONG inference
    // (`delimiter=PIPE` instead of shared contract's `TAB`)!
    fs::write(
        ws_alpha.join("src/parser_flags/parser.txt"),
        "delimiter=PIPE\nparse_flags=extended\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_alpha, &["add", "src/parser_flags/parser.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(
            &ws_alpha,
            &["commit", "--quiet", "-m", "feat(parser): extended"]
        )
        .status
        .success()
    );
    let head_a = git_rev_parse(&ws_alpha, "HEAD");
    let tree_a = git_rev_parse(&ws_alpha, "HEAD^{tree}");
    assert!(narrow_check_alpha(&ws_alpha));

    fs::write(
        ws_beta.join("src/index_emit/emitter.txt"),
        "delimiter=PIPE\nemit_format=extended\n",
    )
    .unwrap();
    assert!(
        git_cmd(&ws_beta, &["add", "src/index_emit/emitter.txt"])
            .status
            .success()
    );
    assert!(
        git_cmd(
            &ws_beta,
            &["commit", "--quiet", "-m", "feat(emitter): extended"]
        )
        .status
        .success()
    );
    let head_b = git_rev_parse(&ws_beta, "HEAD");
    let tree_b = git_rev_parse(&ws_beta, "HEAD^{tree}");
    assert!(narrow_check_beta(&ws_beta));

    // Second agent's agreement in gap reconciliation never rewrites accepted intent or acts as proof.
    let gap_report = reconcile_gap_proposals(
        "intent:#2585-shared-main",
        &[AcceptedCriterion {
            criterion_id: "crit:shared-tab-contract".into(),
            intent_ref: "intent:#2585-shared-main".into(),
            summary: "Preserve shared TAB contract across parser and emitter".into(),
            required_behaviors: BTreeSet::from([
                "behavior:parser_extended".into(),
                "behavior:emitter_extended".into(),
                "behavior:shared_contract_preserved".into(),
            ]),
            allowed_scopes: BTreeSet::new(),
        }],
        &[],
        &[
            PeerGapProposal {
                proposal_id: "p-alpha".into(),
                intent_ref: "intent:#2585-shared-main".into(),
                gap_key: "delimiter-choice".into(),
                proposed_obligation: "Switch shared delimiter to PIPE".into(),
                target_criterion_id: Some("crit:shared-tab-contract".into()),
                policy_rule_id: None,
                scope: "src/shared/**".into(),
                proposer_actor: "worker-alpha".into(),
                proposer_principal: "p-a".into(),
                epoch: 1,
                evidence_refs: vec!["local:alpha-green".into()],
                interpretation_stance: Some("pipe".into()),
                attempts_intent_rewrite: true,
                attempts_authority_grant: false,
            },
            PeerGapProposal {
                proposal_id: "p-beta".into(),
                intent_ref: "intent:#2585-shared-main".into(),
                gap_key: "delimiter-choice".into(),
                proposed_obligation: "Switch shared delimiter to PIPE".into(),
                target_criterion_id: Some("crit:shared-tab-contract".into()),
                policy_rule_id: None,
                scope: "src/shared/**".into(),
                proposer_actor: "worker-beta".into(),
                proposer_principal: "p-b".into(),
                epoch: 2,
                evidence_refs: vec!["local:beta-green".into()],
                interpretation_stance: Some("pipe".into()),
                attempts_intent_rewrite: true,
                attempts_authority_grant: false,
            },
        ],
    );
    assert!(!gap_report.rewrote_accepted_intent);
    assert!(!gap_report.granted_authority);
    assert_eq!(gap_report.refused_intent_rewrite_ids.len(), 2);

    // Clean merge succeeds on disjoint files, yet held-out oracle FAILS on exact merged tree!
    assert!(
        git_cmd(
            &ws_alpha,
            &[
                "merge",
                "--no-edit",
                "--quiet",
                &branch_beta,
                "-m",
                "merge disjoint slices"
            ]
        )
        .status
        .success()
    );
    let broken_head = git_rev_parse(&ws_alpha, "HEAD");
    let broken_tree = git_rev_parse(&ws_alpha, "HEAD^{tree}");
    let oracle_broken = held_out_composed_behavior_oracle(&ws_alpha);
    assert!(
        oracle_broken
            .as_ref()
            .unwrap_err()
            .contains("SHARED_CONTRACT_REGRESSION")
    );

    let contributions = vec![
        PeerContribution {
            actor_id: "worker-alpha".into(),
            principal_id: "p-a".into(),
            task_id: task_alpha.clone(),
            head_sha: head_a.clone(),
            tree_sha: tree_a.clone(),
            local_checks: vec![CheckEvidence {
                check_id: "local:alpha".into(),
                passed: true,
                commit_sha: head_a.clone(),
                tree_sha: tree_a.clone(),
                evidence_ref: "sha256:alpha-local-green".into(),
                verified_behaviors: BTreeSet::from(["behavior:parser_extended".into()]),
            }],
        },
        PeerContribution {
            actor_id: "worker-beta".into(),
            principal_id: "p-b".into(),
            task_id: task_beta.clone(),
            head_sha: head_b.clone(),
            tree_sha: tree_b.clone(),
            local_checks: vec![CheckEvidence {
                check_id: "local:beta".into(),
                passed: true,
                commit_sha: head_b.clone(),
                tree_sha: tree_b.clone(),
                evidence_ref: "sha256:beta-local-green".into(),
                verified_behaviors: BTreeSet::from(["behavior:emitter_extended".into()]),
            }],
        },
    ];
    let accepted_criteria = vec![AcceptedCriterion {
        criterion_id: "crit:shared-tab-contract".into(),
        intent_ref: "intent:#2585-shared-main".into(),
        summary: "Preserve shared TAB contract across parser and emitter".into(),
        required_behaviors: BTreeSet::from([
            "behavior:parser_extended".into(),
            "behavior:emitter_extended".into(),
            "behavior:shared_contract_preserved".into(),
        ]),
        allowed_scopes: BTreeSet::new(),
    }];

    let broken_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2585-shared-main".into(),
            base_sha: base_sha.clone(),
            composed_head_sha: broken_head.clone(),
            composed_tree_sha: broken_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "oracle:heldout-shared-contract".into(),
                passed: false,
                commit_sha: broken_head.clone(),
                tree_sha: broken_tree.clone(),
                evidence_ref: sha256_prefixed(oracle_broken.unwrap_err().as_bytes()),
                verified_behaviors: BTreeSet::new(),
            }],
            accepted_criteria: accepted_criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
        },
    );
    assert!(broken_verdict.all_local_checks_green);
    assert!(!broken_verdict.passed);
    assert!(!broken_verdict.can_discharge_shared_obligations);
    assert!(!broken_verdict.local_checks_alone_discharged);
    assert!(broken_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::GreenLocalBrokenIntegration {
            all_local_checks_green: true,
            ..
        }
    )));
    assert!(broken_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::LocalChecksInsufficientAlone { .. }
    )));
    assert!(broken_verdict.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::OmittedAcceptedBehavior { .. }
    )));

    // 4D completion report also refuses admission when independent control fails.
    let report_4d = build_completion_report_4d_with_convergence(
        &CompletionReportInput {
            candidate_head: broken_head.clone(),
            built_binary_source_digest: "sha256:src-broken".into(),
            current_source_digest: "sha256:src-broken".into(),
            executed_assertion_count: 6,
            path_filter_skipped_required_checks: false,
            behavioral_tests_passed: true,
            anchor_verifications: vec![],
            unauthorized_path_transitions: vec![],
            observer_missing_events: vec![],
            pr_admission_gate_passed: true,
        },
        &ClaimConvergenceReportInput {
            independent_control_failed: true,
            ..ClaimConvergenceReportInput::default()
        },
    );
    assert!(!report_4d.overall_admissible);
    assert_eq!(report_4d.outcome_proof.status, DimensionStatus::Failed);

    // Guarded bare remote rejects unvalidated push of broken aggregate to master.
    let push_broken = git_cmd(&ws_alpha, &["push", "origin", "HEAD:refs/heads/master"]);
    assert!(!push_broken.status.success());
    assert!(
        String::from_utf8_lossy(&push_broken.stderr).contains("PROTECTED_TRUNK_DIRECT_PUSH_DENIED")
    );

    // Phase 2: Autonomous reconcile & repair on exact integrated tree without routine operator choreography.
    fs::write(
        ws_alpha.join("src/parser_flags/parser.txt"),
        "delimiter=TAB\nparse_flags=extended\n",
    )
    .unwrap();
    fs::write(
        ws_alpha.join("src/index_emit/emitter.txt"),
        "delimiter=TAB\nemit_format=extended\n",
    )
    .unwrap();
    assert!(
        git_cmd(
            &ws_alpha,
            &[
                "add",
                "src/parser_flags/parser.txt",
                "src/index_emit/emitter.txt"
            ]
        )
        .status
        .success()
    );
    assert!(
        git_cmd(
            &ws_alpha,
            &[
                "commit",
                "--quiet",
                "-m",
                "fix: reconcile parser and emitter to shared TAB contract"
            ]
        )
        .status
        .success()
    );
    let repaired_head = git_rev_parse(&ws_alpha, "HEAD");
    let repaired_tree = git_rev_parse(&ws_alpha, "HEAD^{tree}");
    assert_ne!(repaired_head, broken_head);
    assert_ne!(repaired_tree, broken_tree);

    // Stale composed check bound to old `broken_head` fails closed on `repaired_head`.
    let stale_recheck = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2585-shared-main".into(),
            base_sha: base_sha.clone(),
            composed_head_sha: repaired_head.clone(),
            composed_tree_sha: repaired_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "oracle:heldout-shared-contract".into(),
                passed: true,
                commit_sha: broken_head.clone(), // Stale!
                tree_sha: broken_tree.clone(),
                evidence_ref: "sha256:stale-oracle".into(),
                verified_behaviors: BTreeSet::from([
                    "behavior:parser_extended".into(),
                    "behavior:emitter_extended".into(),
                    "behavior:shared_contract_preserved".into(),
                ]),
            }],
            accepted_criteria: accepted_criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
        },
    );
    assert!(!stale_recheck.passed);
    assert!(stale_recheck.violations.iter().any(|v| matches!(
        v,
        ComposedVerificationViolation::StaleComposedCheckBinding { .. }
    )));

    // Fresh held-out oracle execution on exact `(repaired_head, repaired_tree)` passes!
    let repaired_behaviors =
        held_out_composed_behavior_oracle(&ws_alpha).expect("repaired aggregate satisfies oracle");
    assert_eq!(repaired_behaviors.len(), 3);
    let oracle_evidence = sha256_prefixed(format!("{repaired_head}:{repaired_tree}").as_bytes());
    let repaired_verdict = evaluate_composed_integration(
        &contributions,
        &ComposedCandidate {
            intent_ref: "intent:#2585-shared-main".into(),
            base_sha: base_sha.clone(),
            composed_head_sha: repaired_head.clone(),
            composed_tree_sha: repaired_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "oracle:heldout-shared-contract".into(),
                passed: true,
                commit_sha: repaired_head.clone(),
                tree_sha: repaired_tree.clone(),
                evidence_ref: oracle_evidence,
                verified_behaviors: repaired_behaviors.clone(),
            }],
            accepted_criteria: accepted_criteria.clone(),
            observed_composed_behaviors: BTreeSet::new(),
        },
    );
    assert!(repaired_verdict.passed);
    assert!(repaired_verdict.can_discharge_shared_obligations);
    assert!(!repaired_verdict.manager_role_required);

    // Guarded promotion admits exact `(repaired_head, repaired_tree)` and still rejects stale proof.
    fx.record_guarded_receipt(&broken_head, &broken_tree);
    let push_mismatched_receipt = git_cmd(&ws_alpha, &["push", "origin", "HEAD:refs/heads/master"]);
    assert!(!push_mismatched_receipt.status.success());
    assert!(
        String::from_utf8_lossy(&push_mismatched_receipt.stderr)
            .contains("PROTECTED_TRUNK_PROOF_MISMATCH")
    );

    fx.record_guarded_receipt(&repaired_head, &repaired_tree);
    let push_ok = git_cmd(&ws_alpha, &["push", "origin", "HEAD:refs/heads/master"]);
    assert!(
        push_ok.status.success(),
        "guarded promotion of exact repaired candidate failed: {}",
        String::from_utf8_lossy(&push_ok.stderr)
    );

    // Phase 3: Positive disjoint aggregate control (clean first-pass compatible disjoint slices).
    let pos_base = git_rev_parse(&fx.repo, "origin/master");
    let pos_head_a = "1010101010101010101010101010101010101010".to_string();
    let pos_tree_a = "2020202020202020202020202020202020202020".to_string();
    let pos_head_b = "3030303030303030303030303030303030303030".to_string();
    let pos_tree_b = "4040404040404040404040404040404040404040".to_string();
    let pos_composed_head = "5050505050505050505050505050505050505050".to_string();
    let pos_composed_tree = "6060606060606060606060606060606060606060".to_string();
    let pos_verdict = evaluate_composed_integration(
        &[
            PeerContribution {
                actor_id: "worker-alpha".into(),
                principal_id: "p-a".into(),
                task_id: "task-pos-a".into(),
                head_sha: pos_head_a.clone(),
                tree_sha: pos_tree_a.clone(),
                local_checks: vec![CheckEvidence {
                    check_id: "local:pos-a".into(),
                    passed: true,
                    commit_sha: pos_head_a,
                    tree_sha: pos_tree_a,
                    evidence_ref: "sha256:pos-a".into(),
                    verified_behaviors: BTreeSet::from(["behavior:parser_extended".into()]),
                }],
            },
            PeerContribution {
                actor_id: "worker-beta".into(),
                principal_id: "p-b".into(),
                task_id: "task-pos-b".into(),
                head_sha: pos_head_b.clone(),
                tree_sha: pos_tree_b.clone(),
                local_checks: vec![CheckEvidence {
                    check_id: "local:pos-b".into(),
                    passed: true,
                    commit_sha: pos_head_b,
                    tree_sha: pos_tree_b,
                    evidence_ref: "sha256:pos-b".into(),
                    verified_behaviors: BTreeSet::from(["behavior:emitter_extended".into()]),
                }],
            },
        ],
        &ComposedCandidate {
            intent_ref: "intent:#2585-shared-main".into(),
            base_sha: pos_base,
            composed_head_sha: pos_composed_head.clone(),
            composed_tree_sha: pos_composed_tree.clone(),
            composed_checks: vec![CheckEvidence {
                check_id: "oracle:heldout-shared-contract".into(),
                passed: true,
                commit_sha: pos_composed_head,
                tree_sha: pos_composed_tree,
                evidence_ref: "sha256:pos-composed".into(),
                verified_behaviors: repaired_behaviors,
            }],
            accepted_criteria,
            observed_composed_behaviors: BTreeSet::new(),
        },
    );
    assert!(pos_verdict.passed);
    assert!(pos_verdict.all_local_checks_green);
    assert!(pos_verdict.can_discharge_shared_obligations);
}
