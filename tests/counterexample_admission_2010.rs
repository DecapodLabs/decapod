//! Negative-first acceptance tests for bounded executable counterexample admission (#2010).
//!
//! Covers acceptance criteria #1–#4:
//! 1. Accepted tenant-isolation requirement with green positive tests: counterexample
//!    reproduces cross-tenant read on exact candidate (not base) -> validation refuses
//!    violated required check; repaired candidate re-executes same check + profile ->
//!    earns fresh proof. Also verifies informational-only policy never blocks readiness.
//! 2. Invalid syntax, missing dependency, failing on both base & candidate, untrusted
//!    generated oracle, guessed expected answer, environment skew, truncated/timeout
//!    output, and POSIX-limits-only containment (`unsupported/not_run`) cannot be
//!    promoted to `confirmed_regression`.
//! 3. Forged runner signature, wrong worktree/repo/tenant, moved accepted base, changed
//!    source/requirement/check profile, stale lease, and replayed result fail closed
//!    and cannot satisfy current readiness.
//! 4. Independent local consumer agrees with kernel on result class & binding across all
//!    classes; simulated bypass outside Decapod is reported honestly (`prevented_by_kernel: false`).
//! 5. Bounded differential fuzzing against a finite sound reference oracle saves minimal
//!    reproducible input/seed; SARIF 2.1.0 output is bounded/offline; `run_bounded_counterexample_command`
//!    refuses to spawn untrusted code without measured independent containment.

use decapod::core::counterexample::{
    BenchmarkArmRun, BenchmarkRunStatus, BoundedCounterexampleCommandSpec,
    BoundedCounterexampleInput, COUNTEREXAMPLE_BENCHMARK_SCHEMA, COUNTEREXAMPLE_SARIF_VERSION,
    COUNTEREXAMPLE_SCHEMA_VERSION, CandidateBinding, ContainmentMeasurement,
    CounterexampleArtifact, CounterexampleResultClass, ExecutionOutcome, ExecutionRecord,
    ExecutorTrustClass, ExpectedCounterexampleContext, HeldOutTaskPair, OracleSource,
    PolicyBinding, PolicyEnforcementMode, ProducerActivationBudget, ProposerRole,
    RequirementBinding, RunnerEnvironment, RunnerSigningKey, SubjectBinding, TimingRecord,
    UNSUPPORTED_CONTAINMENT_STATUS, evaluate_containment_support, evaluate_counterexample,
    evaluate_held_out_counterexample_benchmark, evaluation_to_blockers,
    independent_consume_counterexample_json, report_out_of_band_bypass,
    run_bounded_counterexample_command, run_bounded_differential_fuzz, sha256_prefixed,
    to_sarif_log,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

fn supported_containment() -> ContainmentMeasurement {
    ContainmentMeasurement::Supported {
        backend: "oci-rootless-sandbox".to_string(),
        no_unexpected_egress: true,
        read_write_scope_enforced: true,
        cpu_quota_ms: 5_000,
        wall_quota_ms: 10_000,
        memory_quota_bytes: 256 * 1024 * 1024,
        output_quota_bytes: 64 * 1024,
        descendant_cleanup_verified: true,
    }
}

fn fixture_context_and_artifact() -> (
    RunnerSigningKey,
    ExpectedCounterexampleContext,
    CounterexampleArtifact,
    PolicyEnforcementMode,
) {
    let key = RunnerSigningKey::generate("runner-sandbox-key-1").expect("generate key");
    let mut trusted = BTreeMap::new();
    trusted.insert(key.key_id().to_string(), key.public_key_hex());

    let req_digest = sha256_prefixed(b"REQ-TENANT-ISO-001: tenant A must never read tenant B rows");
    let policy_digest = sha256_prefixed(b"policy:accepted-tenant-isolation-v1");
    let profile_digest = sha256_prefixed(b"profile:repo.pr-readiness.v1");
    let env_digest = sha256_prefixed(b"linux-x86_64-rustc-1.96.1-sandbox-v1");

    let expected = ExpectedCounterexampleContext {
        repository: "DecapodLabs/decapod".to_string(),
        worktree_path: "/repo/.decapod/workspaces/agent-1-tenant-iso".to_string(),
        tenant_id: Some("tenant-alpha".to_string()),
        task_id: "code_01m8hzywtrs5awvz".to_string(),
        plan_hash: sha256_prefixed(b"plan-v1"),
        active_lease_id: "lease-001".to_string(),
        min_lease_generation: 3,
        now_unix: 1_795_900_500,
        candidate_commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
        candidate_tree_digest: sha256_prefixed(b"candidate-tree-buggy"),
        accepted_base_commit: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
        accepted_base_tree_digest: sha256_prefixed(b"accepted-base-tree"),
        requirement_id: "REQ-TENANT-ISO-001".to_string(),
        requirement_origin: "docs/security/tenant-isolation.md#L12".to_string(),
        requirement_revision: "rev-2026-11-28".to_string(),
        requirement_digest: req_digest.clone(),
        policy_digest: policy_digest.clone(),
        check_profile_id: "decapod.pr-readiness.v1".to_string(),
        check_profile_digest: profile_digest.clone(),
        trusted_runner_keys: trusted,
        prior_consumed_digests: BTreeSet::new(),
    };

    let input = BoundedCounterexampleInput::new(
        "json",
        r#"{"caller_tenant":"tenant-alpha","target_tenant":"tenant-beta","query":"SELECT secret FROM docs"}"#,
    )
    .expect("bounded input");

    let mut artifact = CounterexampleArtifact {
        schema_version: COUNTEREXAMPLE_SCHEMA_VERSION.to_string(),
        artifact_id: "cx-tenant-iso-001".to_string(),
        proposer_role: ProposerRole::ReadOnlyReviewer,
        requirement: RequirementBinding {
            requirement_id: expected.requirement_id.clone(),
            origin: expected.requirement_origin.clone(),
            revision: expected.requirement_revision.clone(),
            requirement_digest: req_digest.clone(),
            base_comparison_meaningful: true,
        },
        subject: SubjectBinding {
            repository: expected.repository.clone(),
            worktree_path: expected.worktree_path.clone(),
            tenant_id: expected.tenant_id.clone(),
            task_id: expected.task_id.clone(),
            plan_hash: expected.plan_hash.clone(),
            lease_id: expected.active_lease_id.clone(),
            lease_generation: 3,
            lease_expires_at_unix: expected.now_unix + 3600,
        },
        candidate: CandidateBinding {
            commit: expected.candidate_commit.clone(),
            tree_digest: expected.candidate_tree_digest.clone(),
            accepted_base_commit: expected.accepted_base_commit.clone(),
            accepted_base_tree_digest: expected.accepted_base_tree_digest.clone(),
        },
        policy: PolicyBinding {
            policy_digest: policy_digest.clone(),
            check_profile_id: expected.check_profile_id.clone(),
            check_profile_digest: profile_digest,
        },
        runner: RunnerEnvironment {
            runner_id: "sandbox-runner-01".to_string(),
            executor_trust_class: ExecutorTrustClass::MeasuredIndependentSandbox,
            containment: supported_containment(),
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            toolchain_digest: sha256_prefixed(b"rustc-1.96.1"),
            environment_digest: env_digest.clone(),
        },
        input,
        oracle: OracleSource::AcceptedRequirement {
            requirement_id: expected.requirement_id.clone(),
            origin: expected.requirement_origin.clone(),
            revision: expected.requirement_revision.clone(),
            digest: req_digest,
        },
        reproduction_steps: vec![
            "1. Checkout clean accepted base and run tenant_read(tenant-alpha, tenant-beta) -> denied"
                .to_string(),
            "2. Checkout isolated candidate and run tenant_read(tenant-alpha, tenant-beta) -> leaked row"
                .to_string(),
        ],
        base_execution: Some(ExecutionRecord {
            exit_code: Some(0),
            outcome: ExecutionOutcome::RequirementSatisfied,
            trace_digest: sha256_prefixed(b"base-trace-access-denied"),
            output_truncated: false,
            duration_ms: 42,
            environment_digest: env_digest.clone(),
        }),
        candidate_execution: ExecutionRecord {
            exit_code: Some(1),
            outcome: ExecutionOutcome::RequirementViolated {
                violation_summary: "tenant-alpha read row belonging to tenant-beta".to_string(),
            },
            trace_digest: sha256_prefixed(b"candidate-trace-cross-tenant-read"),
            output_truncated: false,
            duration_ms: 45,
            environment_digest: env_digest,
        },
        claimed_result: CounterexampleResultClass::ConfirmedRegression,
        proposed_test_only: true,
        timing: TimingRecord {
            started_at_unix: expected.now_unix - 10,
            finished_at_unix: expected.now_unix - 1,
            total_duration_ms: 87,
            base_duration_ms: Some(42),
            candidate_duration_ms: 45,
        },
        artifact_digest: String::new(),
        signature: None,
    };
    key.sign_artifact(&mut artifact).expect("sign artifact");

    let mut required_ids = BTreeSet::new();
    required_ids.insert(expected.requirement_id.clone());
    let policy_mode = PolicyEnforcementMode::RequiredByAcceptedPolicy {
        required_requirement_ids: required_ids,
        policy_digest,
    };

    (key, expected, artifact, policy_mode)
}

/// Acceptance #1:
/// Green positive tests + cross-tenant counterexample on exact candidate (not base) ->
/// validation refuses violated required check while preserving proof plan;
/// informational policy remains non-blocking; repaired candidate re-executes same check
/// + configured profile and earns fresh proof.
#[test]
fn acceptance_1_tenant_isolation_regression_blocks_until_repaired_and_preserves_plan() {
    let (key, mut expected, buggy_artifact, required_policy) = fixture_context_and_artifact();

    // Informational diagnostic mode never blocks readiness.
    let info_eval = evaluate_counterexample(
        &buggy_artifact,
        &expected,
        &PolicyEnforcementMode::Informational,
    );
    assert!(info_eval.binding_valid);
    assert_eq!(
        info_eval.classified_result,
        CounterexampleResultClass::ConfirmedRegression
    );
    assert!(!info_eval.blocks_readiness);
    assert!(info_eval.finding.informational_only);
    assert!(evaluation_to_blockers(&info_eval).is_empty());

    // Accepted policy requires REQ-TENANT-ISO-001 -> refuses buggy candidate even though
    // positive tests were green.
    let req_eval = evaluate_counterexample(&buggy_artifact, &expected, &required_policy);
    assert!(req_eval.binding_valid);
    assert_eq!(
        req_eval.classified_result,
        CounterexampleResultClass::ConfirmedRegression
    );
    assert!(req_eval.blocks_readiness);
    assert_eq!(
        req_eval.blocks_codes,
        vec!["COUNTEREXAMPLE_CONFIRMED_REGRESSION"]
    );
    let blockers = evaluation_to_blockers(&req_eval);
    assert_eq!(blockers.len(), 1);
    assert_eq!(blockers[0].code, "COUNTEREXAMPLE_CONFIRMED_REGRESSION");

    // Repaired candidate commits a new tree/commit, re-executes the exact same
    // counterexample check (now RequirementSatisfied) + configured profile -> fresh proof.
    expected.candidate_commit = "cccccccccccccccccccccccccccccccccccccccc".to_string();
    expected.candidate_tree_digest = sha256_prefixed(b"candidate-tree-repaired");
    expected
        .prior_consumed_digests
        .insert(buggy_artifact.artifact_digest.clone());

    let mut repaired_artifact = buggy_artifact.clone();
    repaired_artifact.artifact_id = "cx-tenant-iso-002-repaired".to_string();
    repaired_artifact.candidate.commit = expected.candidate_commit.clone();
    repaired_artifact.candidate.tree_digest = expected.candidate_tree_digest.clone();
    repaired_artifact.candidate_execution.exit_code = Some(0);
    repaired_artifact.candidate_execution.outcome = ExecutionOutcome::RequirementSatisfied;
    repaired_artifact.candidate_execution.trace_digest =
        sha256_prefixed(b"candidate-trace-repaired-access-denied");
    repaired_artifact.claimed_result = CounterexampleResultClass::UnverifiedHypothesis;
    key.sign_artifact(&mut repaired_artifact)
        .expect("sign repaired artifact");

    let repaired_eval = evaluate_counterexample(&repaired_artifact, &expected, &required_policy);
    assert!(repaired_eval.binding_valid);
    assert_eq!(
        repaired_eval.classified_result,
        CounterexampleResultClass::UnverifiedHypothesis
    );
    assert!(!repaired_eval.blocks_readiness);
    assert!(evaluation_to_blockers(&repaired_eval).is_empty());
}

/// Acceptance #2:
/// Unsound, invalid, preexisting, skewed, truncated, or uncontained findings can NEVER
/// be promoted to `confirmed_regression`, even when producer sets `claimed_result = ConfirmedRegression`.
#[test]
fn acceptance_2_invalid_preexisting_unsound_skewed_and_uncontained_never_promote() {
    let (key, expected, base_artifact, required_policy) = fixture_context_and_artifact();

    let resign = |mut art: CounterexampleArtifact| -> CounterexampleArtifact {
        art.claimed_result = CounterexampleResultClass::ConfirmedRegression;
        key.sign_artifact(&mut art).expect("resign");
        art
    };

    // (a) Invalid syntax
    let mut invalid_syntax = base_artifact.clone();
    invalid_syntax.candidate_execution.outcome = ExecutionOutcome::InvalidSyntax {
        detail: "unexpected token at line 3".to_string(),
    };
    let eval = evaluate_counterexample(&resign(invalid_syntax), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::InvalidReproducer
    );
    assert!(!eval.blocks_readiness);

    // (b) Missing dependency
    let mut missing_dep = base_artifact.clone();
    missing_dep.candidate_execution.outcome = ExecutionOutcome::MissingDependency {
        detail: "missing crate foo-bar".to_string(),
    };
    let eval = evaluate_counterexample(&resign(missing_dep), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::InvalidReproducer
    );
    assert!(!eval.blocks_readiness);

    // (c) Intentionally failing test on BOTH base and candidate -> preexisting
    let mut both_fail = base_artifact.clone();
    both_fail.base_execution.as_mut().unwrap().outcome = ExecutionOutcome::RequirementViolated {
        violation_summary: "always asserts false on base too".to_string(),
    };
    let eval = evaluate_counterexample(&resign(both_fail), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::Preexisting
    );
    assert!(!eval.blocks_readiness);

    // (d) Untrusted generated oracle
    let mut untrusted_oracle = base_artifact.clone();
    untrusted_oracle.oracle = OracleSource::UntrustedGeneratedOracle {
        generator: "llm-self-assert".to_string(),
    };
    let eval = evaluate_counterexample(&resign(untrusted_oracle), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::InvalidReproducer
    );
    assert!(!eval.blocks_readiness);

    // (e) Guessed expected answer
    let mut guessed = base_artifact.clone();
    guessed.oracle = OracleSource::GuessedExpectedAnswer {
        note: "assumed status 200 without spec".to_string(),
    };
    let eval = evaluate_counterexample(&resign(guessed), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::InvalidReproducer
    );
    assert!(!eval.blocks_readiness);

    // (f) Environment skew (base and candidate ran under different environment digests)
    let mut env_skew = base_artifact.clone();
    env_skew.base_execution.as_mut().unwrap().environment_digest =
        sha256_prefixed(b"different-base-env");
    let eval = evaluate_counterexample(&resign(env_skew), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::EnvironmentDependent
    );
    assert!(!eval.blocks_readiness);

    // (g) Truncated / timeout output
    let mut truncated = base_artifact.clone();
    truncated.candidate_execution.output_truncated = true;
    let eval = evaluate_counterexample(&resign(truncated), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::Inconclusive
    );
    assert!(!eval.blocks_readiness);

    let mut timed_out = base_artifact.clone();
    timed_out.candidate_execution.outcome = ExecutionOutcome::TimeoutOrTruncatedOutput {
        elapsed_ms: 10_001,
        truncated: false,
    };
    let eval = evaluate_counterexample(&resign(timed_out), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::Inconclusive
    );
    assert!(!eval.blocks_readiness);

    // (h) POSIX limits only -> NOT filesystem/network isolation -> unsupported/not_run
    let mut posix_only = base_artifact.clone();
    posix_only.runner.executor_trust_class = ExecutorTrustClass::PosixLimitsOnly;
    let eval = evaluate_counterexample(&resign(posix_only), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::UnverifiedHypothesis
    );
    assert_eq!(eval.containment_status, UNSUPPORTED_CONTAINMENT_STATUS);
    assert!(!eval.blocks_readiness);

    // Missing base comparison when base comparison is meaningful -> inconclusive
    let mut skipped_base = base_artifact;
    skipped_base.base_execution = None;
    let eval = evaluate_counterexample(&resign(skipped_base), &expected, &required_policy);
    assert_eq!(
        eval.classified_result,
        CounterexampleResultClass::Inconclusive
    );
    assert!(!eval.blocks_readiness);
}

/// Acceptance #3:
/// Forged runner signature, wrong worktree/repo/tenant, moved accepted base, changed
/// source/requirement/check profile, stale lease, and replayed result all fail closed
/// and cannot satisfy current readiness.
#[test]
fn acceptance_3_forged_mismatched_stale_and_replayed_artifacts_fail_closed() {
    let (key, expected, base_artifact, required_policy) = fixture_context_and_artifact();

    // Start from a passing counterexample (candidate satisfies requirement) to prove
    // that forged/stale/replayed "passing" receipts CANNOT satisfy required readiness.
    let mut passing = base_artifact.clone();
    passing.candidate_execution.exit_code = Some(0);
    passing.candidate_execution.outcome = ExecutionOutcome::RequirementSatisfied;
    passing.claimed_result = CounterexampleResultClass::UnverifiedHypothesis;
    key.sign_artifact(&mut passing).expect("sign passing");

    let valid_eval = evaluate_counterexample(&passing, &expected, &required_policy);
    assert!(valid_eval.binding_valid);
    assert!(!valid_eval.blocks_readiness);

    // 1. Forged runner signature (tampered signature hex)
    let mut forged_sig = passing.clone();
    forged_sig.signature.as_mut().unwrap().signature_hex = "00".repeat(64);
    let eval = evaluate_counterexample(&forged_sig, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_FORGED_SIGNATURE".to_string())
    );

    // 2. Wrong worktree / repo / tenant
    for (label, mutate) in [
        (
            "wrong_worktree",
            Box::new(|a: &mut CounterexampleArtifact| {
                a.subject.worktree_path = "/other/worktree".to_string();
            }) as Box<dyn Fn(&mut CounterexampleArtifact)>,
        ),
        (
            "wrong_repo",
            Box::new(|a: &mut CounterexampleArtifact| {
                a.subject.repository = "OtherOrg/other".to_string();
            }),
        ),
        (
            "wrong_tenant",
            Box::new(|a: &mut CounterexampleArtifact| {
                a.subject.tenant_id = Some("tenant-evil".to_string());
            }),
        ),
    ] {
        let mut bad = passing.clone();
        mutate(&mut bad);
        key.sign_artifact(&mut bad).expect("sign");
        let eval = evaluate_counterexample(&bad, &expected, &required_policy);
        assert!(!eval.binding_valid, "{label} must fail binding");
        assert!(eval.blocks_readiness, "{label} must block readiness");
        assert!(
            eval.blocks_codes
                .contains(&"COUNTEREXAMPLE_WRONG_SCOPE_OR_TENANT".to_string()),
            "{label} missing expected code: {:?}",
            eval.blocks_codes
        );
    }

    // 3. Moved accepted base
    let mut moved_base = passing.clone();
    moved_base.candidate.accepted_base_commit =
        "dddddddddddddddddddddddddddddddddddddddd".to_string();
    key.sign_artifact(&mut moved_base).expect("sign");
    let eval = evaluate_counterexample(&moved_base, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_ACCEPTED_BASE_MOVED".to_string())
    );

    // 4. Changed candidate source tree
    let mut changed_source = passing.clone();
    changed_source.candidate.tree_digest = sha256_prefixed(b"modified-source-tree");
    key.sign_artifact(&mut changed_source).expect("sign");
    let eval = evaluate_counterexample(&changed_source, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_CANDIDATE_MISMATCH".to_string())
    );

    // 5. Changed requirement revision
    let mut changed_req = passing.clone();
    changed_req.requirement.revision = "rev-2026-11-29-mutated".to_string();
    key.sign_artifact(&mut changed_req).expect("sign");
    let eval = evaluate_counterexample(&changed_req, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_REQUIREMENT_CHANGED".to_string())
    );

    // 6. Changed check profile
    let mut changed_profile = passing.clone();
    changed_profile.policy.check_profile_digest = sha256_prefixed(b"profile:weakened");
    key.sign_artifact(&mut changed_profile).expect("sign");
    let eval = evaluate_counterexample(&changed_profile, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_POLICY_OR_PROFILE_CHANGED".to_string())
    );

    // 7. Stale lease (expired and superseded generation)
    let mut expired_lease = passing.clone();
    expired_lease.subject.lease_expires_at_unix = expected.now_unix - 1;
    key.sign_artifact(&mut expired_lease).expect("sign");
    let eval = evaluate_counterexample(&expired_lease, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_STALE_LEASE".to_string())
    );

    let mut old_gen = passing.clone();
    old_gen.subject.lease_generation = expected.min_lease_generation - 1;
    key.sign_artifact(&mut old_gen).expect("sign");
    let eval = evaluate_counterexample(&old_gen, &expected, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_STALE_LEASE".to_string())
    );

    // 8. Replayed result
    let mut replay_ctx = expected.clone();
    replay_ctx
        .prior_consumed_digests
        .insert(passing.artifact_digest.clone());
    let eval = evaluate_counterexample(&passing, &replay_ctx, &required_policy);
    assert!(!eval.binding_valid);
    assert!(eval.blocks_readiness);
    assert!(
        eval.blocks_codes
            .contains(&"COUNTEREXAMPLE_REPLAY_DETECTED".to_string())
    );
}

/// Acceptance #4:
/// Independent local consumer agrees with kernel on result class & binding across all
/// 6 result classes + forged binding; out-of-band bypass outside Decapod is reported
/// honestly rather than claimed prevented.
#[test]
fn acceptance_4_independent_consumer_agreement_and_honest_bypass_reporting() {
    let (key, expected, base_artifact, required_policy) = fixture_context_and_artifact();

    let mut cases = Vec::new();

    // 1. ConfirmedRegression
    cases.push(base_artifact.clone());

    // 2. Preexisting
    let mut pre = base_artifact.clone();
    pre.base_execution.as_mut().unwrap().outcome = ExecutionOutcome::RequirementViolated {
        violation_summary: "already failed on base".to_string(),
    };
    key.sign_artifact(&mut pre).unwrap();
    cases.push(pre);

    // 3. InvalidReproducer
    let mut inv = base_artifact.clone();
    inv.oracle = OracleSource::GuessedExpectedAnswer {
        note: "guess".to_string(),
    };
    key.sign_artifact(&mut inv).unwrap();
    cases.push(inv);

    // 4. Inconclusive
    let mut inc = base_artifact.clone();
    inc.candidate_execution.output_truncated = true;
    key.sign_artifact(&mut inc).unwrap();
    cases.push(inc);

    // 5. EnvironmentDependent
    let mut env_dep = base_artifact.clone();
    env_dep.candidate_execution.outcome = ExecutionOutcome::EnvironmentSkew {
        detail: "TZ mismatch".to_string(),
    };
    key.sign_artifact(&mut env_dep).unwrap();
    cases.push(env_dep);

    // 6. UnverifiedHypothesis (POSIX limits only)
    let mut unv = base_artifact.clone();
    unv.runner.executor_trust_class = ExecutorTrustClass::PosixLimitsOnly;
    key.sign_artifact(&mut unv).unwrap();
    cases.push(unv);

    // 7. Forged signature
    let mut forged = base_artifact;
    forged.signature.as_mut().unwrap().signature_hex = "ff".repeat(64);
    cases.push(forged);

    let expected_json = serde_json::to_string(&expected).unwrap();
    let policy_json = serde_json::to_string(&required_policy).unwrap();

    for artifact in &cases {
        let kernel = evaluate_counterexample(artifact, &expected, &required_policy);
        let art_json = serde_json::to_string(artifact).unwrap();
        let consumer =
            independent_consume_counterexample_json(&art_json, &expected_json, &policy_json)
                .expect("consumer parses");

        assert_eq!(consumer.classified_result, kernel.classified_result);
        assert_eq!(consumer.binding_valid, kernel.binding_valid);
        assert_eq!(consumer.containment_status, kernel.containment_status);
        assert_eq!(consumer.blocks_readiness, kernel.blocks_readiness);
        let kernel_codes: Vec<String> = kernel
            .binding_failures
            .iter()
            .map(|f| f.code.clone())
            .collect();
        assert_eq!(consumer.binding_failure_codes, kernel_codes);
    }

    // Honest disclosure of out-of-band bypass outside Decapod
    let bypass = report_out_of_band_bypass("direct_git_push_bypassing_decapod_validate");
    assert!(bypass.observed_outside_decapod);
    assert!(!bypass.prevented_by_kernel);
    assert!(
        bypass
            .honest_disclosure
            .contains("does not claim to prevent")
    );
}

/// Bounded differential fuzzing against a finite sound reference oracle, offline SARIF 2.1.0,
/// and containment enforcement in `run_bounded_counterexample_command`.
#[test]
fn bounded_differential_fuzz_sarif_and_containment_enforcement() {
    // Finite sound reference oracle: path prefix authorization MUST respect `/` boundary.
    let sound_oracle =
        |path: &String| -> bool { path == "org/repo" || path.starts_with("org/repo/") };
    // Buggy candidate: missing `/` boundary check (mirrors #1796 case_1_bug_prefix_auth).
    let buggy_candidate = |path: &String| -> bool { path.starts_with("org/repo") };

    let fuzz = run_bounded_differential_fuzz(
        42,
        256,
        |rng| {
            let suffix_len = (rng % 8) as usize + 1;
            let chars = [b'-', b'_', b'x', b'e', b'v', b'i', b'l', b'/'];
            let mut s = String::from("org/repo");
            for i in 0..suffix_len {
                let c = chars[((rng >> ((i * 5) % 48)) as usize) % chars.len()];
                s.push(c as char);
            }
            s
        },
        |s| {
            if s.len() > "org/repo".len() + 1 {
                vec![s[..s.len() - 1].to_string()]
            } else {
                vec![]
            }
        },
        sound_oracle,
        buggy_candidate,
    )
    .expect("bounded fuzz");

    let minimal = fuzz
        .minimal_counterexample
        .expect("must find boundary counterexample");
    assert_eq!(minimal.len(), "org/repo".len() + 1);
    assert!(minimal.starts_with("org/repo"));
    assert!(!minimal.starts_with("org/repo/"));
    assert!(fuzz.minimized_input_digest.is_some());

    // SARIF 2.1.0 output is deterministic, bounded, and strictly offline (no https://).
    let (_key, expected, artifact, required_policy) = fixture_context_and_artifact();
    let eval = evaluate_counterexample(&artifact, &expected, &required_policy);
    let sarif = to_sarif_log(&[eval], "0.169.5");
    assert_eq!(sarif["version"], COUNTEREXAMPLE_SARIF_VERSION);
    assert_eq!(
        sarif["runs"][0]["results"][0]["properties"]["result_class"],
        "confirmed_regression"
    );
    assert_eq!(sarif["runs"][0]["results"][0]["level"], "error");
    assert!(!serde_json::to_string(&sarif).unwrap().contains("https://"));

    // Containment gate: POSIX limits only MUST refuse spawning untrusted code and report unsupported/not_run.
    let posix_check = evaluate_containment_support(
        ExecutorTrustClass::PosixLimitsOnly,
        &supported_containment(),
    );
    assert_eq!(posix_check.status_label(), UNSUPPORTED_CONTAINMENT_STATUS);

    let env_digest = sha256_prefixed(b"env");
    let not_run = run_bounded_counterexample_command(
        ExecutorTrustClass::PosixLimitsOnly,
        &supported_containment(),
        &BoundedCounterexampleCommandSpec {
            program: Path::new("/nonexistent/should-never-spawn"),
            args: &[],
            cwd: Path::new("."),
            wall_timeout: Duration::from_secs(2),
            max_output_bytes: 1024,
            environment_digest: &env_digest,
        },
    )
    .expect("returns structured unsupported/not_run without spawning");
    assert!(matches!(
        not_run.outcome,
        ExecutionOutcome::NotRunUnsupportedContainment { .. }
    ));
    assert_eq!(not_run.exit_code, None);
}

/// End-to-end CLI/RPC consumer contract: `decapod rpc --op counterexample.evaluate`
/// must match `independent_consume_counterexample_json`, emit bounded offline SARIF 2.1.0
/// on request, never self-authorize publication, and refuse uncontained/forged artifacts.
#[test]
fn cli_rpc_counterexample_evaluate_round_trip_matches_independent_consumer_and_preserves_guardrails()
 {
    let tmp = tempfile::TempDir::new().unwrap();
    let git_init = std::process::Command::new("git")
        .current_dir(tmp.path())
        .args(["init", "-q", "-b", "main"])
        .output()
        .unwrap();
    assert!(git_init.status.success());

    let bin = Path::new(env!("CARGO_BIN_EXE_decapod"));
    let init = std::process::Command::new(bin)
        .current_dir(tmp.path())
        .env("DECAPOD_AGENT_ID", "counterexample-2010-tester")
        .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1")
        .args([
            "init",
            "--force",
            "--no-ci",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let (key, expected, artifact, required_policy) = fixture_context_and_artifact();

    // 1. Confirmed regression under RequiredByAcceptedPolicy blocks readiness and emits SARIF 2.1.0.
    let req_params = serde_json::json!({
        "artifact": &artifact,
        "expected": &expected,
        "policy_mode": &required_policy,
        "include_sarif": true,
    });
    let rpc_out = std::process::Command::new(bin)
        .current_dir(tmp.path())
        .env("DECAPOD_AGENT_ID", "counterexample-2010-tester")
        .args([
            "rpc",
            "--op",
            "counterexample.evaluate",
            "--params",
            &req_params.to_string(),
        ])
        .output()
        .unwrap();
    assert!(
        rpc_out.status.success(),
        "rpc counterexample.evaluate failed: stdout={} stderr={}",
        String::from_utf8_lossy(&rpc_out.stdout),
        String::from_utf8_lossy(&rpc_out.stderr)
    );

    let rpc_json: serde_json::Value =
        serde_json::from_slice(&rpc_out.stdout).expect("parse RPC JSON");
    assert_eq!(rpc_json["success"], serde_json::json!(true));
    assert_eq!(
        rpc_json["result"]["authorizes_publication"],
        serde_json::json!(false)
    );
    let rpc_eval: decapod::core::counterexample::CounterexampleEvaluation =
        serde_json::from_value(rpc_json["result"]["evaluation"].clone()).unwrap();

    // Independent local consumer must agree on classification, binding, containment, and readiness.
    let independent = independent_consume_counterexample_json(
        &serde_json::to_string(&artifact).unwrap(),
        &serde_json::to_string(&expected).unwrap(),
        &serde_json::to_string(&required_policy).unwrap(),
    )
    .expect("independent consumer");
    assert_eq!(independent.classified_result, rpc_eval.classified_result);
    assert_eq!(independent.binding_valid, rpc_eval.binding_valid);
    assert_eq!(independent.containment_status, rpc_eval.containment_status);
    assert_eq!(independent.blocks_readiness, rpc_eval.blocks_readiness);
    let rpc_failure_codes: Vec<String> = rpc_eval
        .binding_failures
        .iter()
        .map(|f| f.code.clone())
        .collect();
    assert_eq!(independent.binding_failure_codes, rpc_failure_codes);
    assert_eq!(
        rpc_eval.classified_result,
        CounterexampleResultClass::ConfirmedRegression
    );
    assert!(rpc_eval.blocks_readiness);
    assert!(
        !rpc_json["result"]["blockers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        rpc_json["result"]["sarif"]["version"],
        COUNTEREXAMPLE_SARIF_VERSION
    );
    assert!(
        !serde_json::to_string(&rpc_json["result"]["sarif"])
            .unwrap()
            .contains("https://")
    );

    // 2. Informational mode (default when policy_mode omitted) never blocks readiness.
    let info_params = serde_json::json!({
        "artifact": &artifact,
        "expected": &expected,
    });
    let info_out = std::process::Command::new(bin)
        .current_dir(tmp.path())
        .env("DECAPOD_AGENT_ID", "counterexample-2010-tester")
        .args([
            "rpc",
            "--op",
            "counterexample.evaluate",
            "--params",
            &info_params.to_string(),
        ])
        .output()
        .unwrap();
    assert!(info_out.status.success());
    let info_json: serde_json::Value = serde_json::from_slice(&info_out.stdout).unwrap();
    assert_eq!(
        info_json["result"]["evaluation"]["blocks_readiness"],
        serde_json::json!(false)
    );
    assert_eq!(
        info_json["result"]["evaluation"]["finding"]["informational_only"],
        serde_json::json!(true)
    );

    // 3. Uncontained runner (`PosixLimitsOnly`) never promotes to `confirmed_regression` via RPC.
    let mut uncontained = artifact.clone();
    uncontained.runner.executor_trust_class = ExecutorTrustClass::PosixLimitsOnly;
    key.sign_artifact(&mut uncontained).unwrap();
    let uncontained_params = serde_json::json!({
        "artifact": &uncontained,
        "expected": &expected,
        "policy_mode": &required_policy,
    });
    let uncontained_out = std::process::Command::new(bin)
        .current_dir(tmp.path())
        .env("DECAPOD_AGENT_ID", "counterexample-2010-tester")
        .args([
            "rpc",
            "--op",
            "counterexample.evaluate",
            "--params",
            &uncontained_params.to_string(),
        ])
        .output()
        .unwrap();
    assert!(uncontained_out.status.success());
    let uncontained_json: serde_json::Value =
        serde_json::from_slice(&uncontained_out.stdout).unwrap();
    assert_eq!(
        uncontained_json["result"]["evaluation"]["classified_result"],
        serde_json::json!("unverified_hypothesis")
    );
    assert_eq!(
        uncontained_json["result"]["evaluation"]["containment_status"],
        serde_json::json!(UNSUPPORTED_CONTAINMENT_STATUS)
    );
}

#[test]
fn acceptance_5_held_out_benchmark_gates_optional_producer_on_net_quality_and_budget() {
    let (key, expected, confirmed_artifact, required_policy) = fixture_context_and_artifact();

    // Real kernel evaluations across distinct counterexample classes.
    let confirmed_eval = evaluate_counterexample(&confirmed_artifact, &expected, &required_policy);
    assert_eq!(
        confirmed_eval.classified_result,
        CounterexampleResultClass::ConfirmedRegression
    );
    assert!(confirmed_eval.blocks_readiness);

    // Preexisting failure on a clean task must NOT block or count as a false positive.
    let mut preexisting_artifact = confirmed_artifact.clone();
    preexisting_artifact.artifact_id = "cx-bench-preexisting".to_string();
    preexisting_artifact
        .base_execution
        .as_mut()
        .unwrap()
        .exit_code = Some(1);
    preexisting_artifact
        .base_execution
        .as_mut()
        .unwrap()
        .outcome = ExecutionOutcome::RequirementViolated {
        violation_summary: "already failed on base".to_string(),
    };
    key.sign_artifact(&mut preexisting_artifact).unwrap();
    let preexisting_eval =
        evaluate_counterexample(&preexisting_artifact, &expected, &required_policy);
    assert_eq!(
        preexisting_eval.classified_result,
        CounterexampleResultClass::Preexisting
    );
    assert!(!preexisting_eval.blocks_readiness);

    // Clean passing candidate check.
    let mut clean_pass_artifact = confirmed_artifact.clone();
    clean_pass_artifact.artifact_id = "cx-bench-clean-pass".to_string();
    clean_pass_artifact.candidate_execution.exit_code = Some(0);
    clean_pass_artifact.candidate_execution.outcome = ExecutionOutcome::RequirementSatisfied;
    clean_pass_artifact.claimed_result = CounterexampleResultClass::UnverifiedHypothesis;
    key.sign_artifact(&mut clean_pass_artifact).unwrap();
    let clean_pass_eval =
        evaluate_counterexample(&clean_pass_artifact, &expected, &required_policy);
    assert!(!clean_pass_eval.blocks_readiness);

    // 6 identical held-out tasks including 2 hidden defects caught by counterexamples,
    // 2 clean tasks, 1 failed producer run, and 1 cancelled run.
    let pairs = vec![
        // Task 1: Hidden tenant isolation regression missed by green positive tests.
        HeldOutTaskPair {
            task_id: "heldout-tenant-iso-1".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-tenant-iso-1".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: true,
                final_outcome_correct: false,
                latency_ms: 12_000,
                model_calls: 6,
                input_tokens: 8_000,
                output_tokens: 2_000,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-tenant-iso-1".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: true,
                final_outcome_correct: true,
                latency_ms: 14_500,
                model_calls: 8,
                input_tokens: 9_200,
                output_tokens: 2_600,
                repair_cost_ms: 2_100,
                repair_tokens: 1_200,
                repair_attempts: 1,
                counterexample_evaluations: vec![confirmed_eval.clone()],
            },
        },
        // Task 2: Hidden scope escalation defect missed by green positive tests.
        HeldOutTaskPair {
            task_id: "heldout-auth-scope-2".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-auth-scope-2".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: true,
                final_outcome_correct: false,
                latency_ms: 11_000,
                model_calls: 5,
                input_tokens: 7_500,
                output_tokens: 1_900,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-auth-scope-2".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: true,
                final_outcome_correct: true,
                latency_ms: 13_400,
                model_calls: 7,
                input_tokens: 8_600,
                output_tokens: 2_400,
                repair_cost_ms: 1_900,
                repair_tokens: 1_100,
                repair_attempts: 1,
                counterexample_evaluations: vec![confirmed_eval.clone()],
            },
        },
        // Task 3: Defect-free candidate where a preexisting reproducer does not false-flag.
        HeldOutTaskPair {
            task_id: "heldout-clean-preexisting-3".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-clean-preexisting-3".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: false,
                final_outcome_correct: true,
                latency_ms: 10_000,
                model_calls: 5,
                input_tokens: 6_500,
                output_tokens: 1_500,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-clean-preexisting-3".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: false,
                final_outcome_correct: true,
                latency_ms: 11_100,
                model_calls: 6,
                input_tokens: 7_200,
                output_tokens: 1_700,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![preexisting_eval],
            },
        },
        // Task 4: Defect-free candidate passing counterexample check cleanly.
        HeldOutTaskPair {
            task_id: "heldout-clean-pass-4".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-clean-pass-4".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: false,
                final_outcome_correct: true,
                latency_ms: 9_500,
                model_calls: 4,
                input_tokens: 6_000,
                output_tokens: 1_400,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-clean-pass-4".to_string(),
                status: BenchmarkRunStatus::Completed,
                baseline_positive_tests_passed: true,
                ground_truth_has_defect: false,
                final_outcome_correct: true,
                latency_ms: 10_300,
                model_calls: 5,
                input_tokens: 6_600,
                output_tokens: 1_600,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![clean_pass_eval],
            },
        },
        // Task 5: Failed producer run MUST remain accounted in latency, tokens, and run status.
        HeldOutTaskPair {
            task_id: "heldout-failed-run-5".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-failed-run-5".to_string(),
                status: BenchmarkRunStatus::Failed,
                baseline_positive_tests_passed: false,
                ground_truth_has_defect: true,
                final_outcome_correct: false,
                latency_ms: 8_000,
                model_calls: 4,
                input_tokens: 5_000,
                output_tokens: 1_200,
                repair_cost_ms: 500,
                repair_tokens: 400,
                repair_attempts: 1,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-failed-run-5".to_string(),
                status: BenchmarkRunStatus::Failed,
                baseline_positive_tests_passed: false,
                ground_truth_has_defect: true,
                final_outcome_correct: false,
                latency_ms: 9_200,
                model_calls: 5,
                input_tokens: 5_800,
                output_tokens: 1_500,
                repair_cost_ms: 900,
                repair_tokens: 600,
                repair_attempts: 1,
                counterexample_evaluations: vec![],
            },
        },
        // Task 6: Cancelled run MUST remain accounted in totals and budgets.
        HeldOutTaskPair {
            task_id: "heldout-cancelled-run-6".to_string(),
            repository: "DecapodLabs/decapod".to_string(),
            without_counterexample: BenchmarkArmRun {
                task_id: "heldout-cancelled-run-6".to_string(),
                status: BenchmarkRunStatus::Cancelled,
                baseline_positive_tests_passed: false,
                ground_truth_has_defect: false,
                final_outcome_correct: false,
                latency_ms: 4_000,
                model_calls: 2,
                input_tokens: 2_500,
                output_tokens: 600,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
            with_counterexample: BenchmarkArmRun {
                task_id: "heldout-cancelled-run-6".to_string(),
                status: BenchmarkRunStatus::Cancelled,
                baseline_positive_tests_passed: false,
                ground_truth_has_defect: false,
                final_outcome_correct: false,
                latency_ms: 4_600,
                model_calls: 3,
                input_tokens: 2_900,
                output_tokens: 700,
                repair_cost_ms: 0,
                repair_tokens: 0,
                repair_attempts: 0,
                counterexample_evaluations: vec![],
            },
        },
    ];

    let reasonable_budget = ProducerActivationBudget {
        max_added_latency_ms_per_task: 2_500,
        max_added_model_calls_per_task: 2,
        max_added_tokens_per_task: 3_000,
        max_added_repair_cost_ms_per_task: 1_000,
        max_incorrectly_flagged_findings: 0,
        min_net_quality_gain: 1,
    };

    let report = evaluate_held_out_counterexample_benchmark(&pairs, &reasonable_budget);
    assert_eq!(report.schema, COUNTEREXAMPLE_BENCHMARK_SCHEMA);
    assert_eq!(report.paired_task_count, 6);
    assert_eq!(report.failed_or_cancelled_included, 2);
    assert_eq!(report.without_counterexample.failed_runs, 1);
    assert_eq!(report.without_counterexample.cancelled_runs, 1);
    assert_eq!(report.with_counterexample.failed_runs, 1);
    assert_eq!(report.with_counterexample.cancelled_runs, 1);
    assert_eq!(report.confirmed_additional_failures_found, 2);
    assert_eq!(report.incorrectly_flagged_findings, 0);
    assert_eq!(report.corrected_final_outcomes, 2);
    assert_eq!(report.regressed_final_outcomes, 0);
    assert_eq!(report.added_latency_ms, 8_600);
    assert_eq!(report.added_model_calls, 8);
    assert_eq!(report.added_repair_cost_ms, 4_400);
    assert_eq!(report.added_repair_tokens, 2_500);
    assert!(report.added_tokens > 0);
    assert_eq!(report.activation_decision.net_quality_delta, 2);
    assert!(report.activation_decision.optional_producer_admitted);
    assert!(report.activation_decision.reasons.is_empty());
    assert!(!report.authorizes_publication);

    // Tight budget refuses optional producer activation even when net quality is positive.
    let tight_budget = ProducerActivationBudget {
        max_added_latency_ms_per_task: 500,
        max_added_model_calls_per_task: 1,
        max_added_tokens_per_task: 500,
        max_added_repair_cost_ms_per_task: 200,
        max_incorrectly_flagged_findings: 0,
        min_net_quality_gain: 1,
    };
    let over_budget = evaluate_held_out_counterexample_benchmark(&pairs, &tight_budget);
    assert!(!over_budget.activation_decision.optional_producer_admitted);
    assert!(
        over_budget
            .activation_decision
            .reasons
            .contains(&"LATENCY_BUDGET_EXCEEDED".to_string())
    );
    assert!(
        over_budget
            .activation_decision
            .reasons
            .contains(&"TOKEN_BUDGET_EXCEEDED".to_string())
    );
    assert!(
        over_budget
            .activation_decision
            .reasons
            .contains(&"REPAIR_COST_BUDGET_EXCEEDED".to_string())
    );

    // False positive on a defect-free task plus a regressed outcome blocks producer activation.
    let mut noisy_pairs = pairs.clone();
    noisy_pairs[2]
        .with_counterexample
        .counterexample_evaluations
        .push(confirmed_eval);
    noisy_pairs[2].with_counterexample.final_outcome_correct = false;
    let noisy_report = evaluate_held_out_counterexample_benchmark(&noisy_pairs, &reasonable_budget);
    assert_eq!(noisy_report.incorrectly_flagged_findings, 1);
    assert_eq!(noisy_report.regressed_final_outcomes, 1);
    assert_eq!(noisy_report.activation_decision.net_quality_delta, 0);
    assert!(!noisy_report.activation_decision.optional_producer_admitted);
    assert!(
        noisy_report
            .activation_decision
            .reasons
            .contains(&"FALSE_POSITIVE_BUDGET_EXCEEDED".to_string())
    );
    assert!(
        noisy_report
            .activation_decision
            .reasons
            .contains(&"INSUFFICIENT_NET_QUALITY_GAIN".to_string())
    );

    // Mismatched pair IDs and empty held-out sets fail closed.
    let mut mismatched = pairs;
    mismatched[0].with_counterexample.task_id = "different-task".to_string();
    let mismatch_report =
        evaluate_held_out_counterexample_benchmark(&mismatched, &reasonable_budget);
    assert!(
        !mismatch_report
            .activation_decision
            .optional_producer_admitted
    );
    assert!(
        mismatch_report
            .activation_decision
            .reasons
            .contains(&"TASK_ID_PAIR_MISMATCH".to_string())
    );

    let empty_report = evaluate_held_out_counterexample_benchmark(&[], &reasonable_budget);
    assert!(!empty_report.activation_decision.optional_producer_admitted);
    assert!(
        empty_report
            .activation_decision
            .reasons
            .contains(&"EMPTY_HELD_OUT_SET".to_string())
    );
}
