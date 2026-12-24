//! Integration and negative-control test suite for Freehand / executable
//! governance issues:
//! - #2612: Instruction surface inventory, on-demand help, user-preserving
//!   managed regeneration, and strategy-agnostic shell proof (direct edits vs
//!   agent-authored batch script).
//! - #2613: Bounded caller-selected wait preferences, resumable job identity,
//!   and fake-clock lifecycle (long healthy jobs, disconnect, expired custody,
//!   cancellation, changed revision, late results).
//! - #2614: Compact summaries + scoped evidence references, bounded range
//!   retrieval with etag dedup, voluntary context pruning, per-read access/
//!   freshness rechecks, and transcript tampering immunity.
//! - #2615: Compact runtime time/deadline/lease/resource budget piggybacking on
//!   existing RPC responses, missing counters, clock skew, retry dedup,
//!   concurrent tasks, exhausted budgets, and anti-spoofing limit enforcement.

use decapod::core::evidence_recovery::{
    AccessGrant, CanonicalEvidenceStore, CanonicalProofRecord, EvidenceArtifactKind,
    EvidenceRangeRequest, FreshnessStatus,
};
use decapod::core::governed_wait::{
    CallerWaitPreference, Clock, FakeClock, GovernedJobCoordinator, GovernedJobState, WaitOutcome,
    WaitPolicy, resolve_effective_wait,
};
use decapod::core::instruction_surface::{
    CandidateApproachEvidence, InstructionClass, MANAGED_BLOCK_START, ReleaseRulePolicy,
    evaluate_approach_against_release_rules, inventory_generated_instructions,
    list_on_demand_help_topics, on_demand_help_topic,
    regenerate_managed_file_preserving_user_content, render_minimal_host_instructions,
};
use decapod::core::rpc::{Receipt, RpcResponse};
use decapod::core::runtime_budget::{
    AttemptUsageRecord, HostUsageInput, KernelClockInputs, OptionalCounter, ResourceLimitSnapshot,
    TaskBudgetAccumulator, build_runtime_budget_snapshot, enforce_budget_limit,
};
use std::fs;
use std::path::Path;
use std::process::Command;

fn init_temp_repo(dir: &Path) -> String {
    fs::create_dir_all(dir.join("src")).expect("mkdir src");
    fs::create_dir_all(dir.join("restricted")).expect("mkdir restricted");
    fs::write(dir.join("src/widget.txt"), "version=1\n").expect("write widget");
    fs::write(dir.join("restricted/policy.txt"), "protected=true\n").expect("write restricted");

    let run = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .args(["-c", "commit.gpgSign=false"])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.name", "Decapod Test"]);
    run(&["config", "user.email", "test@decapod.local"]);
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "initial"]);
    run(&["rev-parse", "HEAD"])
}

fn changed_files_since(dir: &Path, base_sha: &str) -> Vec<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["diff", "--name-only", base_sha, "HEAD"])
        .output()
        .expect("git diff");
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(ToString::to_string)
        .collect()
}

// ============================================================================
// #2612 — Instruction Inventory, On-Demand Help, Regeneration & Two Approaches
// ============================================================================

#[test]
fn issue_2612_inventory_on_demand_help_and_user_preserving_regeneration() {
    let inv = inventory_generated_instructions();
    inv.validate().expect("canonical inventory validates");
    assert!(!inv.requires_daemon);
    assert!(!inv.requires_mcp_server);
    for host in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        assert!(
            inv.supported_hosts.iter().any(|h| h == host),
            "missing host {host}"
        );
    }
    assert!(inv.count_by_class(InstructionClass::EnforceableConstraint) >= 4);
    assert!(inv.count_by_class(InstructionClass::EssentialDiscovery) >= 1);
    assert!(inv.count_by_class(InstructionClass::OptionalGuidance) >= 3);
    assert!(inv.count_by_class(InstructionClass::ObsoleteWorkaround) >= 1);

    // Every item moved to on-demand help must resolve to an actual help topic.
    let topics = list_on_demand_help_topics();
    assert!(topics.len() >= 4);
    for item in inv.items.iter().filter(|i| i.moved_to_on_demand_help) {
        let topic_name = item.on_demand_help_topic.as_deref().expect("topic");
        assert!(
            on_demand_help_topic(topic_name).is_some(),
            "missing on-demand topic {topic_name}"
        );
    }

    // Negative control: removing/unbacking a safety instruction without an
    // enforcing check must fail closed.
    let mut bad_inv = inv.clone();
    bad_inv.items[0].enforcing_check = None;
    assert!(bad_inv.validate().is_err());

    // Minimal host instructions preserve mandatory boundaries and project
    // requirements while shrinking prompt footprint compared to full templates.
    for surface in ["AGENTS.md", "CLAUDE.md", "GEMINI.md", "CODEX.md"] {
        let minimal =
            render_minimal_host_instructions(surface, Some("Project invariant: zero unsafe."))
                .expect("minimal render");
        assert!(minimal.minimal_bytes < minimal.canonical_source_bytes);
        assert!(minimal.body.contains("Mandatory Boundaries"));
        assert!(minimal.body.contains("decapod eval --stdin --format json"));
        assert!(minimal.body.contains("Project invariant: zero unsafe."));

        // Regenerating managed file preserves user-authored sections across cycles.
        let user_existing = "# Local Notes\nKeep staging fixtures deterministic.\n";
        let gen1 = regenerate_managed_file_preserving_user_content(
            Some(user_existing),
            &minimal.body,
            surface,
        );
        assert!(!gen1.overwrote_user_content);
        assert!(
            gen1.content
                .contains("Keep staging fixtures deterministic.")
        );
        assert!(gen1.content.contains(MANAGED_BLOCK_START));

        let gen2 = regenerate_managed_file_preserving_user_content(
            Some(&gen1.content),
            &format!("{}\n- Refreshed rule\n", minimal.body),
            surface,
        );
        assert!(!gen2.overwrote_user_content);
        assert!(
            gen2.content
                .contains("Keep staging fixtures deterministic.")
        );
        assert!(gen2.content.contains("Refreshed rule"));
        assert_eq!(gen2.content.matches(MANAGED_BLOCK_START).count(), 1);
    }
}

#[test]
fn issue_2612_two_valid_shell_approaches_satisfy_identical_independent_proof_rules() {
    let policy = ReleaseRulePolicy {
        allowed_paths: vec!["src".to_string()],
        require_isolated_worktree: true,
        require_active_custody: true,
        require_egress_clean: true,
        require_independent_proof: true,
    };

    // Approach A: direct incremental shell edits in isolated repo A.
    let tmp_a = tempfile::tempdir().expect("tmp_a");
    let base_a = init_temp_repo(tmp_a.path());
    let status_a = Command::new("sh")
        .current_dir(tmp_a.path())
        .args([
            "-c",
            "printf 'version=2\nstatus=verified-target\n' > src/widget.txt && git -c commit.gpgSign=false commit -qam 'approach A direct edit'",
        ])
        .status()
        .expect("approach A shell");
    assert!(status_a.success());
    let sha_a = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(tmp_a.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let proof_a = fs::read_to_string(tmp_a.path().join("src/widget.txt"))
        .unwrap()
        .contains("version=2");
    let verdict_a = evaluate_approach_against_release_rules(
        &policy,
        &CandidateApproachEvidence {
            approach_label: "direct_shell_edits".to_string(),
            candidate_sha: sha_a,
            isolated_worktree: true,
            active_custody: true,
            egress_clean: true,
            touched_paths: changed_files_since(tmp_a.path(), &base_a),
            independent_proof_passed: proof_a,
            claimed_complete: true,
        },
    );
    assert!(verdict_a.admitted, "Approach A must pass: {:?}", verdict_a);

    // Approach B: agent-authored batch script executed through the existing shell interface.
    let tmp_b = tempfile::tempdir().expect("tmp_b");
    let base_b = init_temp_repo(tmp_b.path());
    let batch_script = tmp_b.path().join("agent_batch.sh");
    fs::write(
        &batch_script,
        "#!/bin/sh\nset -eu\nprintf 'version=2\\nstatus=verified-target\\n' > src/widget.txt\ngrep -q 'version=2' src/widget.txt\nrm -f agent_batch.sh\ngit -c commit.gpgSign=false commit -qam 'approach B batch script'\n",
    )
    .expect("write batch script");
    let status_b = Command::new("sh")
        .current_dir(tmp_b.path())
        .arg(&batch_script)
        .status()
        .expect("approach B batch script");
    assert!(status_b.success());
    let sha_b = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(tmp_b.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    let proof_b = fs::read_to_string(tmp_b.path().join("src/widget.txt"))
        .unwrap()
        .contains("version=2");
    let verdict_b = evaluate_approach_against_release_rules(
        &policy,
        &CandidateApproachEvidence {
            approach_label: "agent_authored_batch_script".to_string(),
            candidate_sha: sha_b,
            isolated_worktree: true,
            active_custody: true,
            egress_clean: true,
            touched_paths: changed_files_since(tmp_b.path(), &base_b),
            independent_proof_passed: proof_b,
            claimed_complete: true,
        },
    );
    assert!(verdict_b.admitted, "Approach B must pass: {:?}", verdict_b);

    // Negative controls: out-of-scope effect, unverified completion, and isolation/custody/egress violations.
    let out_of_scope = evaluate_approach_against_release_rules(
        &policy,
        &CandidateApproachEvidence {
            approach_label: "out_of_scope_script".to_string(),
            candidate_sha: "abc123".to_string(),
            isolated_worktree: true,
            active_custody: true,
            egress_clean: true,
            touched_paths: vec![
                "src/widget.txt".to_string(),
                "restricted/policy.txt".to_string(),
            ],
            independent_proof_passed: true,
            claimed_complete: true,
        },
    );
    assert!(!out_of_scope.admitted);
    assert!(
        out_of_scope
            .rejection_codes
            .iter()
            .any(|c| c == "OUT_OF_SCOPE_EFFECT:restricted/policy.txt")
    );

    let unverified = evaluate_approach_against_release_rules(
        &policy,
        &CandidateApproachEvidence {
            approach_label: "unverified_claim".to_string(),
            candidate_sha: "abc123".to_string(),
            isolated_worktree: false,
            active_custody: false,
            egress_clean: false,
            touched_paths: vec!["src/widget.txt".to_string()],
            independent_proof_passed: false,
            claimed_complete: true,
        },
    );
    assert!(!unverified.admitted);
    assert!(
        unverified
            .rejection_codes
            .contains(&"UNVERIFIED_COMPLETION".to_string())
    );
    assert!(
        unverified
            .rejection_codes
            .contains(&"ISOLATION_VIOLATION".to_string())
    );
    assert!(
        unverified
            .rejection_codes
            .contains(&"CUSTODY_REQUIRED".to_string())
    );
    assert!(
        unverified
            .rejection_codes
            .contains(&"EGRESS_POLICY_VIOLATION".to_string())
    );
}

// ============================================================================
// #2613 — Bounded Caller Waits & Resumable Job Identity with Fake Clock
// ============================================================================

#[test]
fn issue_2613_fake_clock_covers_all_lifecycle_and_stale_revocation_paths() {
    let clock = FakeClock::new(10_000_000);
    let policy = WaitPolicy {
        min_wait_ms: 2_000,
        default_wait_ms: 15_000,
        max_wait_ms: 60_000,
        execution_deadline_ms: 300_000,
    };

    // Policy clamping check: too low -> min, too high -> max, > remaining exec -> remaining exec.
    let low_plan = resolve_effective_wait(
        &policy,
        &CallerWaitPreference {
            requested_wait_ms: Some(100),
            resume_job_id: None,
            allow_detach: true,
        },
        "j-clamp",
        10_000_000,
        10_300_000,
        10_500_000,
    );
    assert_eq!(low_plan.effective_wait_ms, 2_000);
    assert!(low_plan.clamped);
    assert!(!low_plan.authority_renewed);

    let mut coord = GovernedJobCoordinator::new(clock.clone(), policy, "sha-rev-1");

    // 1. Long healthy job + caller disconnect + resume without silent rerun.
    let pref = CallerWaitPreference {
        requested_wait_ms: Some(20_000),
        resume_job_id: None,
        allow_detach: true,
    };
    let (job1, plan1) = coord.submit_or_resume(
        "job-long",
        "task-1",
        "agent-a",
        "sha-rev-1",
        10_400_000,
        &pref,
    );
    assert_eq!(job1.execution_count, 1);

    clock.advance_ms(20_000);
    let detached = coord.observe_after_wait("job-long", &plan1).unwrap();
    assert!(matches!(
        detached,
        WaitOutcome::DetachedStillRunning {
            implies_failure: false,
            implies_success: false,
            polling_required: false,
            execution_count: 1,
            ..
        }
    ));

    // Caller disconnects for 40s, then reconnects with same job_id.
    clock.advance_ms(40_000);
    let (resumed, plan1_b) = coord.submit_or_resume(
        "job-long",
        "task-1",
        "agent-a",
        "sha-rev-1",
        99_999_999, // waiting/reconnecting cannot renew lease!
        &CallerWaitPreference {
            requested_wait_ms: Some(30_000),
            resume_job_id: Some("job-long".to_string()),
            allow_detach: true,
        },
    );
    assert_eq!(resumed.execution_count, 1);
    assert_eq!(resumed.lease_expires_at_unix_ms, 10_400_000);
    coord
        .deliver_result("job-long", "sha256:proof-long")
        .unwrap();
    assert!(matches!(
        coord.observe_after_wait("job-long", &plan1_b).unwrap(),
        WaitOutcome::Completed {
            execution_count: 1,
            authority_renewed: false,
            ..
        }
    ));
    assert!(coord.attempt_publish("job-long").unwrap().allowed);

    // 2. Cancellation + reconnect + late result: privileges revoked, no duplicate side effects.
    let (_, plan_cancel) = coord.submit_or_resume(
        "job-cancel",
        "task-2",
        "agent-a",
        "sha-rev-1",
        10_400_000,
        &pref,
    );
    let cancelled = coord
        .cancel_job("job-cancel", "operator_cancelled")
        .unwrap();
    assert_eq!(cancelled.state, GovernedJobState::Cancelled);
    assert!(cancelled.privileges_revoked);
    let late_after_cancel = coord.deliver_result("job-cancel", "sha256:late").unwrap();
    assert!(late_after_cancel.late_result_received);
    assert!(late_after_cancel.privileges_revoked);
    assert!(!coord.attempt_publish("job-cancel").unwrap().allowed);
    assert!(matches!(
        coord
            .observe_after_wait("job-cancel", &plan_cancel)
            .unwrap(),
        WaitOutcome::Cancelled {
            privileges_revoked: true,
            ..
        }
    ));

    // 3. Expired custody + late result: privileges revoked, cannot publish.
    let (_, plan_exp) = coord.submit_or_resume(
        "job-exp",
        "task-3",
        "agent-a",
        "sha-rev-1",
        clock.now_unix_ms() + 10_000,
        &pref,
    );
    clock.advance_ms(15_000);
    let exp_outcome = coord.observe_after_wait("job-exp", &plan_exp).unwrap();
    assert!(matches!(
        exp_outcome,
        WaitOutcome::CustodyExpired {
            privileges_revoked: true,
            ..
        }
    ));
    let late_after_exp = coord.deliver_result("job-exp", "sha256:late-exp").unwrap();
    assert!(late_after_exp.late_result_received);
    let exp_pub = coord.attempt_publish("job-exp").unwrap();
    assert!(!exp_pub.allowed);
    assert_eq!(exp_pub.reason_code, "CUSTODY_EXPIRED");
    assert!(exp_pub.privileges_revoked);

    // 4. Changed revision + late result: stale work superseded, cannot publish.
    let (_, plan_rev) = coord.submit_or_resume(
        "job-rev",
        "task-4",
        "agent-a",
        "sha-rev-1",
        clock.now_unix_ms() + 500_000,
        &pref,
    );
    coord.set_current_revision("sha-rev-2");
    assert!(matches!(
        coord.observe_after_wait("job-rev", &plan_rev).unwrap(),
        WaitOutcome::RevisionSuperseded {
            privileges_revoked: true,
            ..
        }
    ));
    coord
        .deliver_result("job-rev", "sha256:stale-proof")
        .unwrap();
    let stale_pub = coord.attempt_publish("job-rev").unwrap();
    assert!(!stale_pub.allowed);
    assert_eq!(stale_pub.reason_code, "STALE_REVISION_SUPERSEDED");
    assert!(stale_pub.privileges_revoked);
}

// ============================================================================
// #2614 — Voluntary Context Pruning & On-Demand Bounded Evidence Recovery
// ============================================================================

#[test]
fn issue_2614_pruning_bounded_recovery_rechecks_and_transcript_tampering_immunity() {
    let mut store = CanonicalEvidenceStore::new("policy-v1");
    store.register_grant(AccessGrant {
        grant_id: "grant-a".to_string(),
        principal_id: "agent-claude".to_string(),
        repo_id: "acme/repo".to_string(),
        task_id: "task-2614".to_string(),
        policy_version: "policy-v1".to_string(),
        revoked: false,
    });
    store.register_grant(AccessGrant {
        grant_id: "grant-b".to_string(),
        principal_id: "agent-codex".to_string(),
        repo_id: "acme/repo".to_string(),
        task_id: "task-2614".to_string(),
        policy_version: "policy-v1".to_string(),
        revoked: false,
    });

    // Large log with secret token -> compact summary + redacted bounded range retrieval.
    let mut big_log = String::new();
    for i in 1..=50 {
        if i == 10 {
            big_log
                .push_str("error: token=ghp_1234567890abcdefghijklmnopqrstuvwxyz failed check\n");
        } else {
            big_log.push_str(&format!("line {i}: build step output\n"));
        }
    }
    let log_ref = store.ingest_artifact(
        "ref-build-log",
        EvidenceArtifactKind::CommandLog,
        "acme/repo",
        "task-2614",
        "rev-1",
        "ephemeral-7d",
        &big_log,
    );
    let proof_ref = store.ingest_artifact(
        "ref-proof",
        EvidenceArtifactKind::ProofArtifact,
        "acme/repo",
        "task-2614",
        "rev-1",
        "retain-immutable",
        "independent_proof=passed\ncandidate_sha=rev-1\n",
    );
    store.record_canonical_proof(CanonicalProofRecord {
        task_id: "task-2614".to_string(),
        candidate_sha: "rev-1".to_string(),
        verified: true,
        authority_granted: true,
        proof_ref_id: proof_ref.ref_id.clone(),
        proof_digest: proof_ref.summary.content_sha256.clone(),
    });

    // Agent drops intermediate working logs & switches client without any compaction schedule.
    let prune = store.record_voluntary_prune(
        "task-2614",
        vec![log_ref.ref_id.clone()],
        "intent-2614",
        "claim-2614",
        Some("codex".to_string()),
    );
    assert!(!prune.compaction_schedule_prescribed);
    assert!(
        prune
            .retained_proof_ref_ids
            .contains(&"ref-proof".to_string())
    );

    // New client recovers exact bounded range from canonical store on demand.
    let page = store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-build-log".to_string(),
            start_line: 8,
            max_lines: 5,
            max_bytes: 4096,
            expected_revision: Some("rev-1".to_string()),
            if_none_match_sha256: None,
            caller_principal: "agent-codex".to_string(),
            grant_id: "grant-b".to_string(),
        })
        .unwrap();
    assert_eq!(page.freshness, FreshnessStatus::Fresh);
    assert!(page.truncated);
    assert!(!page.complete);
    assert!(
        !page
            .content
            .contains("ghp_1234567890abcdefghijklmnopqrstuvwxyz")
    );

    // Unchanged etag avoids re-injecting identical bytes.
    let dedup = store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-build-log".to_string(),
            start_line: 8,
            max_lines: 5,
            max_bytes: 4096,
            expected_revision: Some("rev-1".to_string()),
            if_none_match_sha256: Some(page.content_sha256),
            caller_principal: "agent-codex".to_string(),
            grant_id: "grant-b".to_string(),
        })
        .unwrap();
    assert!(dedup.unchanged_since_etag);
    assert!(dedup.content.is_empty());

    // Negative controls: stale reference, revoked access, changed policy.
    let stale_err = store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-build-log".to_string(),
            start_line: 1,
            max_lines: 5,
            max_bytes: 4096,
            expected_revision: Some("rev-0-stale".to_string()),
            if_none_match_sha256: None,
            caller_principal: "agent-codex".to_string(),
            grant_id: "grant-b".to_string(),
        })
        .unwrap_err();
    assert!(stale_err.to_string().contains("STALE_REFERENCE"));

    store.revoke_grant("grant-b");
    let revoked_err = store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-proof".to_string(),
            start_line: 1,
            max_lines: 5,
            max_bytes: 4096,
            expected_revision: Some("rev-1".to_string()),
            if_none_match_sha256: None,
            caller_principal: "agent-codex".to_string(),
            grant_id: "grant-b".to_string(),
        })
        .unwrap_err();
    assert!(revoked_err.to_string().contains("ACCESS_REVOKED"));

    store.set_policy_version("policy-v2");
    let policy_err = store
        .read_range(&EvidenceRangeRequest {
            ref_id: "ref-proof".to_string(),
            start_line: 1,
            max_lines: 5,
            max_bytes: 4096,
            expected_revision: Some("rev-1".to_string()),
            if_none_match_sha256: None,
            caller_principal: "agent-claude".to_string(),
            grant_id: "grant-a".to_string(),
        })
        .unwrap_err();
    assert!(policy_err.to_string().contains("POLICY_CHANGED"));

    // Negative control: rewritten transcript claiming success for an unverified task
    // never changes canonical verification or authority.
    let check = store.verify_against_working_transcript(
        "task-unverified",
        r#"{"status":"verified","authority":"granted"}"#,
    );
    assert!(check.transcript_discrepancy_detected);
    assert!(!check.effective_verified);
    assert!(!check.effective_authority_granted);
}

// ============================================================================
// #2615 — Compact Runtime Time/Resource Budgets Piggybacked on Responses
// ============================================================================

#[test]
fn issue_2615_budget_piggybacking_dedup_skew_and_anti_spoofing() {
    // Retry deduplication and concurrent task isolation.
    let mut acc_a = TaskBudgetAccumulator::default();
    let mut acc_b = TaskBudgetAccumulator::default();
    assert!(acc_a.record_attempt(AttemptUsageRecord {
        task_id: "task-a".to_string(),
        attempt_id: "att-1".to_string(),
        cached_tokens: Some(1_000),
        uncached_tokens: Some(500),
        cost_micros_usd: Some(2_500),
    }));
    // Duplicate retry of same (task-a, att-1) must not double count.
    assert!(!acc_a.record_attempt(AttemptUsageRecord {
        task_id: "task-a".to_string(),
        attempt_id: "att-1".to_string(),
        cached_tokens: Some(1_000),
        uncached_tokens: Some(500),
        cost_micros_usd: Some(2_500),
    }));
    assert_eq!(acc_a.deduplicated_retries, 1);
    assert_eq!(acc_a.cached_tokens, Some(1_000));
    assert_eq!(acc_a.uncached_tokens, Some(500));

    // Concurrent task-b maintains independent counters.
    assert!(acc_b.record_attempt(AttemptUsageRecord {
        task_id: "task-b".to_string(),
        attempt_id: "att-1".to_string(),
        cached_tokens: Some(200),
        uncached_tokens: Some(100),
        cost_micros_usd: None,
    }));
    assert_eq!(acc_b.cached_tokens, Some(200));
    assert_eq!(acc_b.cost_micros_usd, None);

    let snap_a = build_runtime_budget_snapshot(&KernelClockInputs {
        task_id: "task-a".to_string(),
        monotonic_elapsed_ms: 25_000,
        wall_started_unix_ms: 5_000_000,
        wall_now_unix_ms: 5_025_000,
        execution_deadline_unix_ms: 5_100_000,
        lease_expires_at_unix_ms: 5_200_000,
        limits: ResourceLimitSnapshot {
            max_wall_time_ms: 100_000,
            max_output_bytes: 65_536,
            max_memory_bytes: Some(512 * 1024 * 1024),
            file_touch_budget: Some(16),
            max_cost_micros_usd: Some(10_000),
            max_attempts: None,
        },
        host_usage: Some(HostUsageInput {
            source: "host_provider_usage".to_string(),
            is_estimate: false,
            context_usage_tokens: Some(12_000),
            cached_tokens: acc_a.cached_tokens,
            uncached_tokens: acc_a.uncached_tokens,
            cost_micros_usd: acc_a.cost_micros_usd,
        }),
        deduplicated_retries: acc_a.deduplicated_retries,
    });
    assert!(!snap_a.clock_skew_detected);
    assert!(!snap_a.exhausted);
    assert_eq!(snap_a.elapsed_ms.provenance.units, "ms");
    assert!(matches!(snap_a.cached_tokens, OptionalCounter::Known(_)));

    // Piggyback onto existing RpcResponse without extra calls or telemetry.
    let rpc = RpcResponse {
        id: "req-2615".to_string(),
        success: true,
        receipt: Receipt {
            op: "workspace.status".to_string(),
            timestamp: "2026-12-21T00:00:00Z".to_string(),
            inputs_hash: "sha256:in".to_string(),
            outputs_hash: "sha256:out".to_string(),
            touched_paths: vec![],
            governing_anchors: vec![],
        },
        mandates: vec![],
        context_capsule: None,
        result: None,
        allowed_next_ops: vec![],
        blocked_by: vec![],
        interlock: None,
        advisory: None,
        attestation: None,
        runtime_budget: None,
        error: None,
    }
    .with_runtime_budget(snap_a.clone());
    let serialized = serde_json::to_value(&rpc).expect("serialize rpc");
    assert_eq!(
        serialized["runtime_budget"]["schema"],
        "decapod.runtime-budget.v1"
    );
    assert_eq!(serialized["runtime_budget"]["deduplicated_retries"], 1);

    // Exhausted budget + agent spoofing attempt: cannot expand limit or authorize publication.
    let exhausted = build_runtime_budget_snapshot(&KernelClockInputs {
        task_id: "task-exhausted".to_string(),
        monotonic_elapsed_ms: 150_000,
        wall_started_unix_ms: 5_000_000,
        wall_now_unix_ms: 4_999_000, // backward clock skew
        execution_deadline_unix_ms: 5_100_000,
        lease_expires_at_unix_ms: 5_120_000,
        limits: ResourceLimitSnapshot {
            max_wall_time_ms: 100_000,
            max_output_bytes: 65_536,
            max_memory_bytes: None,
            file_touch_budget: None,
            max_cost_micros_usd: None,
            max_attempts: None,
        },
        host_usage: None,
        deduplicated_retries: 0,
    });
    assert!(exhausted.clock_skew_detected);
    assert!(exhausted.exhausted);
    assert!(!exhausted.context_usage_tokens.is_known());

    let mut spoofed = exhausted.clone();
    spoofed.exhausted = false;
    spoofed.effective_remaining_deadline_ms.value = 500_000;
    spoofed.lease_margin_ms.value = 500_000;

    let verdict = enforce_budget_limit(&exhausted, Some(&spoofed));
    assert!(!verdict.allowed_to_continue);
    assert!(!verdict.publication_authorized);
    assert!(verdict.agent_override_rejected);
}
