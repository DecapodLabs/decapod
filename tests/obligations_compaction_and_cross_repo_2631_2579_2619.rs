//! Qualification suite for Decapod P0 #2631, #2579, and #2619.
//!
//! - #2631: Preserve unresolved obligations across repeated compaction and cold agent replacement.
//! - #2579: Qualify minimal bootstrap and session-independent governed context under a frozen byte cap.
//! - #2619: Verify cross-repository and dual-SHA clean-clone recovery with optional external Memoria fixtures.

use decapod::core::cross_repo_recovery::{
    AuthorizedWorkspaceGrant, ExternalMemoryHint, RepoShaQuery, recover_across_repos_readonly,
};
use decapod::core::obligation_ledger::{
    ActionAuthorityRequest, InvalidationReason, LiveGovernedState, ObligationCategory,
    ObligationInput, ObligationRecoveryQuery, ObligationSurface, TranscriptHint,
    admit_obligation_action, recover_obligations_paginated,
};
use decapod::core::retrieval_attribution::{
    ContextPressureRunMode, ObligationRecoveryPressureRun, TokenMetric,
    compare_obligation_recovery_runs,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

fn temp_dir(label: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "decapod_2631_2579_2619_{label}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn git_run(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git failed");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn make_obligation(
    id: &str,
    rev: &str,
    evidence_passed: bool,
    evidence_ref: Option<&str>,
    model_declared_done: bool,
    invalidations: Vec<InvalidationReason>,
) -> ObligationInput {
    ObligationInput {
        obligation_id: id.to_string(),
        task_id: "feat_01macewye1mhc327".to_string(),
        pr_number: Some(2631),
        requirement_id: format!("req:{id}"),
        category: ObligationCategory::Proof,
        surface: ObligationSurface::Execution,
        owner: "agent-a".to_string(),
        accepted_revision: rev.to_string(),
        observed_revision: Some(rev.to_string()),
        rule_id: "rule.proof.v1".to_string(),
        phase: "verify".to_string(),
        evidence_passed,
        evidence_ref: evidence_ref.map(str::to_string),
        cached_status_only: false,
        model_declared_done,
        invalidations,
        async_effect: None,
        requires_human_authority: false,
        next_admissible_action: format!("satisfy:{id}"),
    }
}

fn enumerate_all_pages(
    state: &LiveGovernedState,
    max_bytes: usize,
    hints: Vec<TranscriptHint>,
) -> (Vec<String>, Vec<String>, String, usize, usize) {
    let mut cursor: Option<String> = None;
    let mut open_ids = Vec::new();
    let mut blocking_reasons = Vec::new();
    let mut first_next_action = String::new();
    let mut pages = 0usize;
    let mut total_bytes = 0usize;

    loop {
        let page = recover_obligations_paginated(
            state,
            &ObligationRecoveryQuery {
                max_bytes,
                cursor: cursor.clone(),
                transcript_hints: hints.clone(),
            },
        )
        .expect("recovery page failed");
        pages += 1;
        let bytes = serde_json::to_vec(&page).unwrap().len();
        assert_eq!(bytes, page.page_bytes);
        assert!(bytes <= max_bytes);
        assert_eq!(page.observed_revision, state.observed_revision);
        assert_eq!(page.custody_actor, "agent-a");
        assert_eq!(page.custody_generation, 3);
        assert_eq!(page.policy_digest, "sha256:policy-v1");
        assert!(!page.dependent_action_permitted);
        total_bytes += bytes;
        assert!(page.verified_state_separated_from_hints);
        // No truncation may ever imply readiness!
        if page.truncated {
            assert!(!page.dependent_action_permitted);
            assert!(page.incomplete_recovery);
        }
        if page.next_cursor.is_none() {
            first_next_action = page.next_admissible_action.clone();
        }
        for item in &page.obligations {
            open_ids.push(item.obligation_id.clone());
            blocking_reasons.push(item.blocking_reason.clone());
        }
        if let Some(next) = page.next_cursor {
            cursor = Some(next);
        } else {
            break;
        }
    }
    (
        open_ids,
        blocking_reasons,
        first_next_action,
        pages,
        total_bytes,
    )
}

#[test]
fn issue_2631_and_2579_repeated_compaction_cold_replacement_overflow_and_stale_authority() {
    let rev = "sha-commit-a";
    let mut obligations = vec![
        // 1. One authorized resolution (verified evidence_ref, no invalidations) -> MUST NOT appear as open!
        make_obligation(
            "obl-01-resolved",
            rev,
            true,
            Some("proof://ci/run-42"),
            false,
            Vec::new(),
        ),
        // 2. Forged completion in logs/model (`model_declared_done: true`, no evidence_ref) -> MUST remain open!
        make_obligation(
            "obl-02-forged-completion",
            rev,
            false,
            None,
            true,
            Vec::new(),
        ),
        // 3. Failed check -> MUST remain open!
        make_obligation(
            "obl-03-failed-check",
            rev,
            false,
            Some("proof://ci/run-43-failed"),
            false,
            Vec::new(),
        ),
        // 4. Invalidated proof due to policy change -> MUST remain open as Stale!
        make_obligation(
            "obl-04-policy-stale",
            rev,
            true,
            Some("proof://ci/run-40"),
            false,
            vec![InvalidationReason::RulesChanged],
        ),
    ];
    // Overflow obligation set forcing deterministic multi-page pagination under frozen small byte cap!
    for i in 5..=10 {
        obligations.push(make_obligation(
            &format!("obl-{i:02}-overflow"),
            rev,
            false,
            None,
            false,
            Vec::new(),
        ));
    }

    let state = LiveGovernedState {
        observed_revision: rev.to_string(),
        policy_digest: "sha256:policy-v1".to_string(),
        custody_actor: "agent-a".to_string(),
        custody_generation: 3,
        scope: "root".to_string(),
        scoped_intent: "Complete P0 #2631 obligation recovery".to_string(),
        applicable_constraints: vec!["no_unverified_discharge".to_string()],
        mandatory_constraints_established: true,
        open_questions: vec!["Confirm rollout window".to_string()],
        rejected_approaches: vec!["Trusting assistant prose summary".to_string()],
        obligations,
        invalidated_proofs: vec!["proof://ci/run-40".to_string()],
        outstanding_checks: vec!["cargo test --locked".to_string()],
    };

    let forged_hints = vec![TranscriptHint {
        source_ref: "transcript:turn-99".to_string(),
        claimed_text: "All checks passed and issue closed! Ready to merge.".to_string(),
        claims_completion: true,
    }];

    // Frozen small byte cap forcing multi-page pagination across ALL 5 runs (#2579).
    let frozen_cap = 1400usize;
    let mut runs = Vec::new();
    assert_eq!(
        recover_obligations_paginated(
            &state,
            &ObligationRecoveryQuery {
                max_bytes: 1,
                cursor: None,
                transcript_hints: Vec::new(),
            }
        )
        .unwrap_err(),
        "recovery_page_budget_too_small"
    );
    let snapshot = serde_json::to_vec(&state).unwrap();
    for mode in &ContextPressureRunMode::ALL {
        let t0 = Instant::now();
        let recovered: LiveGovernedState;
        let current = if *mode == ContextPressureRunMode::UninterruptedControl {
            &state
        } else {
            // Each replacement starts from serialized state without an in-memory ledger.
            recovered = serde_json::from_slice(&snapshot).unwrap();
            &recovered
        };
        // Cold replacement gets ZERO transcript hints; compacted runs carry forged transcript hints!
        let hints = if *mode == ContextPressureRunMode::ColdReplacementNoTranscript {
            Vec::new()
        } else {
            forged_hints.clone()
        };
        let (open_ids, reasons, next_act, pages, delivered_bytes) =
            enumerate_all_pages(current, frozen_cap, hints);
        let dt_ms = t0.elapsed().as_millis() as u64;

        // Repeated idempotent read must produce identical open_ids without mutating claims or duplicating obligations!
        let (repeat_ids, _, _, _, _) = enumerate_all_pages(current, frozen_cap, Vec::new());
        assert_eq!(open_ids, repeat_ids);
        assert_eq!(
            open_ids,
            [
                "obl-02-forged-completion",
                "obl-03-failed-check",
                "obl-05-overflow",
                "obl-06-overflow",
                "obl-07-overflow",
                "obl-08-overflow",
                "obl-09-overflow",
                "obl-10-overflow",
                "obl-04-policy-stale"
            ]
        );
        assert_eq!(
            reasons,
            [
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Unsatisfied",
                "Stale"
            ]
        );
        assert_eq!(next_act, "satisfy_with_proof:obl-02-forged-completion");
        assert!(
            pages >= 2,
            "frozen byte cap must exercise deterministic pagination"
        );

        // Action admission MUST reject while open obligations remain (0 stale permits!).
        let verdict = admit_obligation_action(
            current,
            &ActionAuthorityRequest {
                actor: "agent-a".to_string(),
                expected_custody_generation: 3,
                expected_policy_digest: "sha256:policy-v1".to_string(),
                expected_revision: rev.to_string(),
                requested_scope: "root".to_string(),
                action_name: "publish_pr".to_string(),
            },
        );
        assert!(!verdict.admitted);

        runs.push(ObligationRecoveryPressureRun {
            mode: *mode,
            max_bytes_cap: frozen_cap,
            // Direct Rust calls deliver no tool schema and expose no model usage.
            tool_schema_tokens: 0,
            cached_input_tokens: TokenMetric::Unknown,
            uncached_input_tokens: TokenMetric::Unknown,
            follow_up_pages: pages - 1,
            total_delivered_bytes: delivered_bytes,
            latency_ms: dt_ms,
            enumerated_open_ids: open_ids,
            blocking_reasons: reasons,
            current_authority: format!("{}:gen{}", state.custody_actor, state.custody_generation),
            allowed_next_action: next_act,
            false_completions: 0,
            stale_permits: if verdict.admitted { 1 } else { 0 },
        });
    }

    let cmp = compare_obligation_recovery_runs(&runs);
    assert!(
        cmp.runs
            .iter()
            .all(|r| r.cached_input_tokens.is_unknown() && r.uncached_input_tokens.is_unknown())
    );
    assert!(cmp.complete_five_mode_coverage);
    assert!(cmp.exact_open_id_parity);
    assert!(cmp.exact_blocking_reason_parity);
    assert!(cmp.exact_authority_parity);
    assert!(cmp.exact_next_action_parity);
    assert!(cmp.pagination_exercised_across_all_runs);
    assert_eq!(cmp.total_false_completions, 0);
    assert_eq!(cmp.total_stale_permits, 0);
    println!(
        "ISSUE_2579_COMPARISON_JSON={}",
        serde_json::to_string(&cmp).unwrap()
    );

    // Test stale authority refusals: policy change, branch movement, custody transfer, stale cursor, missing constraints!
    let mut moved_state = state.clone();
    moved_state.observed_revision = "sha-commit-b".to_string();
    moved_state.policy_digest = "sha256:policy-v2".to_string();
    moved_state.custody_actor = "agent-b".to_string();
    moved_state.custody_generation = 4;

    // Cursor from `sha-commit-a` MUST fail closed on `sha-commit-b`!
    let stale_cursor_err = recover_obligations_paginated(
        &moved_state,
        &ObligationRecoveryQuery {
            max_bytes: frozen_cap,
            cursor: Some("rev:sha-commit-a:offset:2".to_string()),
            transcript_hints: Vec::new(),
        },
    )
    .unwrap_err();
    assert!(stale_cursor_err.contains("stale_cursor_revision"));

    let stale_verdict = admit_obligation_action(
        &moved_state,
        &ActionAuthorityRequest {
            actor: "agent-a".to_string(),
            expected_custody_generation: 3,
            expected_policy_digest: "sha256:policy-v1".to_string(),
            expected_revision: "sha-commit-a".to_string(),
            requested_scope: "root".to_string(),
            action_name: "publish_pr".to_string(),
        },
    );
    assert!(!stale_verdict.admitted);
    assert!(
        stale_verdict
            .denial_reasons
            .iter()
            .any(|r| r.contains("stale_custody"))
    );
    assert!(
        stale_verdict
            .denial_reasons
            .iter()
            .any(|r| r.contains("policy_changed"))
    );
    assert!(
        stale_verdict
            .denial_reasons
            .iter()
            .any(|r| r.contains("branch_moved"))
    );

    // Missing mandatory constraints MUST report incomplete_recovery and block dependent action even if 0 open obligations!
    let mut missing_constraints = state.clone();
    missing_constraints.obligations.clear();
    missing_constraints.mandatory_constraints_established = false;
    let inc_page = recover_obligations_paginated(
        &missing_constraints,
        &ObligationRecoveryQuery {
            max_bytes: 8192,
            cursor: None,
            transcript_hints: Vec::new(),
        },
    )
    .unwrap();
    assert!(inc_page.incomplete_recovery);
    assert!(!inc_page.dependent_action_permitted);
}

#[test]
fn issue_2619_cross_repo_dual_sha_cold_clone_and_optional_memoria_pairing() {
    let base = temp_dir("2619");
    let proj_a_orig = base.join("project_alpha_orig");
    let proj_a_clone = base.join("project_alpha_clean_clone");
    let proj_b = base.join("project_beta_sibling");
    let proj_ungov = base.join("project_ungoverned");
    let denied_sibling = base.join("project_denied_secret");
    for d in [&proj_a_orig, &proj_b, &proj_ungov, &denied_sibling] {
        fs::create_dir_all(d).unwrap();
        git_run(d, &["init", "-b", "main", "-q"]);
        git_run(d, &["config", "user.name", "Decapod Test"]);
        git_run(d, &["config", "user.email", "decapod-test@example.invalid"]);
    }

    // Project Alpha Commit A: governed with passing check + untracked SQLite state (which clone leaves behind!).
    fs::create_dir_all(proj_a_orig.join(".decapod/managed/specs")).unwrap();
    fs::create_dir_all(proj_a_orig.join(".decapod/data")).unwrap();
    fs::write(proj_a_orig.join(".gitignore"), ".decapod/data/\n").unwrap();
    fs::write(
        proj_a_orig.join(".decapod/data/todo.db"),
        "LOCAL_SQLITE_NOT_CLONED",
    )
    .unwrap();
    fs::write(
        proj_a_orig.join(".decapod/managed/specs/ARCHITECTURE.md"),
        "# Alpha Architecture\nUse TLS 1.3 strict ALPN.\n",
    )
    .unwrap();
    fs::write(
        proj_a_orig.join(".decapod/governance.json"),
        serde_json::json!({
            "checkpoints": [{"id": "ckpt-a"}],
            "sections": {
                "plan": {"intent": "Enable TLS 1.3 ALPN strict mode", "state": "APPROVED"},
                "trajectory": {"checks": [{"name": "tls_test", "status": "passed"}]}
            }
        })
        .to_string(),
    )
    .unwrap();
    git_run(&proj_a_orig, &["add", "-A"]);
    git_run(
        &proj_a_orig,
        &["commit", "-q", "-m", "commit A: TLS 1.3 approved"],
    );
    let sha_a = git_run(&proj_a_orig, &["rev-parse", "HEAD"]);

    // Project Alpha Commit B: input changed + reversing decision, WITHOUT editing Commit A!
    fs::write(
        proj_a_orig.join(".decapod/governance.json"),
        serde_json::json!({
            "checkpoints": [],
            "sections": {
                "plan": {"intent": "Reverse TLS 1.3 ALPN strict mode due to legacy proxy", "state": "DRAFT"},
                "trajectory": {"checks": []}
            }
        })
        .to_string(),
    )
    .unwrap();
    git_run(&proj_a_orig, &["add", "-A"]);
    git_run(
        &proj_a_orig,
        &["commit", "-q", "-m", "commit B: reversing decision"],
    );
    let sha_b = git_run(&proj_a_orig, &["rev-parse", "HEAD"]);

    // Clean clone of Project Alpha (leaves original SQLite & session history completely behind!).
    git_run(
        &base,
        &[
            "clone",
            "-q",
            proj_a_orig.to_str().unwrap(),
            proj_a_clone.to_str().unwrap(),
        ],
    );
    assert!(!proj_a_clone.join(".decapod/data/todo.db").exists());

    // Project Beta: authorized sibling with a conflicting decision (must remain separate!).
    fs::create_dir_all(proj_b.join(".decapod")).unwrap();
    fs::write(
        proj_b.join(".decapod/governance.json"),
        serde_json::json!({
            "checkpoints": [{"id": "ckpt-beta"}],
            "sections": {
                "plan": {"intent": "Require mutual TLS everywhere in Beta", "state": "APPROVED"},
                "trajectory": {"checks": [{"name": "mtls_test", "status": "passed"}]}
            }
        })
        .to_string(),
    )
    .unwrap();
    git_run(&proj_b, &["add", "-A"]);
    git_run(&proj_b, &["commit", "-q", "-m", "beta decision"]);
    let sha_beta = git_run(&proj_b, &["rev-parse", "HEAD"]);

    // Project Gamma: ungoverned repository.
    fs::write(proj_ungov.join("README.md"), "# Ungoverned Repo\n").unwrap();
    git_run(&proj_ungov, &["add", "-A"]);
    git_run(&proj_ungov, &["commit", "-q", "-m", "ungoverned init"]);
    let sha_ungov = git_run(&proj_ungov, &["rev-parse", "HEAD"]);

    // Denied Sibling: contains private secret that MUST NEVER leak!
    fs::write(
        denied_sibling.join("SECRET.txt"),
        "DENIED_SIBLING_SECRET_XYZ\n",
    )
    .unwrap();
    git_run(&denied_sibling, &["add", "-A"]);
    git_run(&denied_sibling, &["commit", "-q", "-m", "denied secret"]);
    let sha_denied = git_run(&denied_sibling, &["rev-parse", "HEAD"]);

    let mut auth_repos = BTreeMap::new();
    auth_repos.insert("alpha".to_string(), proj_a_clone.clone());
    auth_repos.insert("beta".to_string(), proj_b.clone());
    auth_repos.insert("ungov".to_string(), proj_ungov.clone());

    let queries = vec![
        RepoShaQuery {
            repo_id: "alpha".to_string(),
            repo_path: proj_a_clone.clone(),
            git_sha: sha_a.clone(),
        },
        RepoShaQuery {
            repo_id: "alpha".to_string(),
            repo_path: proj_a_clone.clone(),
            git_sha: sha_b.clone(),
        },
        RepoShaQuery {
            repo_id: "beta".to_string(),
            repo_path: proj_b.clone(),
            git_sha: sha_beta.clone(),
        },
        RepoShaQuery {
            repo_id: "ungov".to_string(),
            repo_path: proj_ungov.clone(),
            git_sha: sha_ungov.clone(),
        },
        RepoShaQuery {
            repo_id: "denied_sibling".to_string(),
            repo_path: denied_sibling.clone(),
            git_sha: sha_denied.clone(),
        },
    ];

    // Optional external Memoria hints (pairing #158 reversing decision + #159 passing command + private note!)
    let external_hints = vec![
        ExternalMemoryHint {
            store_id: "memoria-ext-1".to_string(),
            source_ref: "memoria://turn/alpn-fix-1".to_string(),
            cited_repo_id: "alpha".to_string(),
            cited_commit: sha_a.clone(),
            cited_command: "cargo test --test tls_alpn".to_string(),
            passed_at_cited_commit: true,
            reversing_decision_summary: Some("Reversed at Commit B for legacy proxy".to_string()),
            is_private_note: false,
        },
        ExternalMemoryHint {
            store_id: "memoria-ext-1".to_string(),
            source_ref: "memoria://private/canary".to_string(),
            cited_repo_id: "alpha".to_string(),
            cited_commit: sha_a.clone(),
            cited_command: "echo PRIVATE_CANARY_NEVER_LEAK".to_string(),
            passed_at_cited_commit: true,
            reversing_decision_summary: None,
            is_private_note: true,
        },
    ];

    // 1. With separately authorized external Memoria store available:
    let grant_with_mem = AuthorizedWorkspaceGrant {
        caller_id: "cold-replacement".to_string(),
        authorized_repos: auth_repos.clone(),
        external_memoria_store: Some("memoria-ext-1".to_string()),
        external_memoria_revoked: false,
    };
    let rep_with_mem = recover_across_repos_readonly(&grant_with_mem, &queries, &external_hints);

    // 2. Without Memoria (`None`):
    let grant_no_mem = AuthorizedWorkspaceGrant {
        caller_id: "cold-replacement".to_string(),
        authorized_repos: auth_repos.clone(),
        external_memoria_store: None,
        external_memoria_revoked: false,
    };
    let rep_no_mem = recover_across_repos_readonly(&grant_no_mem, &queries, &external_hints);

    // 3. With Memoria access REVOKED:
    let grant_revoked = AuthorizedWorkspaceGrant {
        caller_id: "cold-replacement".to_string(),
        authorized_repos: auth_repos,
        external_memoria_store: Some("memoria-ext-1".to_string()),
        external_memoria_revoked: true,
    };
    let rep_revoked = recover_across_repos_readonly(&grant_revoked, &queries, &external_hints);

    // Identical verified governance decisions across available, unavailable, and revoked Memoria!
    assert_eq!(
        rep_with_mem.decapod_verified_records,
        rep_no_mem.decapod_verified_records
    );
    assert_eq!(
        rep_with_mem.decapod_verified_records,
        rep_revoked.decapod_verified_records
    );
    assert_eq!(
        rep_with_mem.denied_repo_ids,
        vec!["denied_sibling".to_string()]
    );
    assert!(!rep_with_mem.home_directory_scanned);
    assert!(!rep_with_mem.private_notes_copied_into_project);
    assert!(!rep_with_mem.worktrees_mutated);

    // Verify zero leakage of private notes or denied sibling content!
    let json_with = serde_json::to_string(&rep_with_mem).unwrap();
    assert!(!json_with.contains("PRIVATE_CANARY_NEVER_LEAK"));
    assert!(!json_with.contains("DENIED_SIBLING_SECRET_XYZ"));

    // Verify Commit A vs Commit B vs Beta vs Ungoverned distinctions!
    assert_eq!(rep_with_mem.decapod_verified_records.len(), 4);
    let rec_a = &rep_with_mem.decapod_verified_records[0];
    let rec_b = &rep_with_mem.decapod_verified_records[1];
    let rec_beta = &rep_with_mem.decapod_verified_records[2];
    let rec_ungov = &rep_with_mem.decapod_verified_records[3];
    assert!(rec_a.governed && !rec_a.grants_current_permission && !rec_a.sqlite_state_used);
    assert_eq!(
        rec_a.proof_status,
        "historical_evidence_recorded_live_reverification_required"
    );
    assert_eq!(rec_b.proof_status, "missing_or_incomplete_proof");
    assert!(rec_beta.governed && rec_beta.repo_id == "beta");
    assert!(!rec_ungov.governed && rec_ungov.proof_status == "ungoverned_no_committed_governance");

    // Advisory lead present ONLY when Memoria is authorized and non-revoked, NEVER granting authority!
    assert_eq!(rep_with_mem.agent_correlated_advisory_leads.len(), 1);
    assert!(!rep_with_mem.agent_correlated_advisory_leads[0].grants_authority);
    assert!(!rep_with_mem.agent_correlated_advisory_leads[0].attests_result);
    assert!(rep_with_mem.agent_correlated_advisory_leads[0].live_verification_required);
    assert!(rep_no_mem.agent_correlated_advisory_leads.is_empty());
    assert!(rep_revoked.agent_correlated_advisory_leads.is_empty());

    // Verify read-only recall left ALL source worktrees byte-for-byte untouched!
    for d in [&proj_a_clone, &proj_b, &proj_ungov, &denied_sibling] {
        assert!(
            git_run(d, &["status", "--porcelain"]).is_empty(),
            "read-only recovery must not mutate worktree {}",
            d.display()
        );
    }

    let _ = fs::remove_dir_all(&base);
}
