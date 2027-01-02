//! Comprehensive integration & black-box CLI/RPC conformance tests for
//! Horizon-1/2 Wave 5 open-source kernel contracts:
//! - #2452: Verification depth envelopes (flakiness, mutation/fuzz, perf, chaos/DR)
//!   and content-addressed AI/ML artifact lineage gates
//! - #2453: Schema-evolution compatibility proofs, metadata-only PII/egress data
//!   governance (zero row sampling), and vendor-neutral exact-integer
//!   commit-correlated resource metering
//! - #2456: Human & Non-Human principal contract, compositional RBAC/ABAC/ReBAC,
//!   and bidirectional OIDC/SAML/SPIFFE/X.509 federation
//! - #2459: Evidence-backed engineering maturity scorecards & declarative
//!   production-readiness rubrics (`decapod scorecard`, `observe.scorecard`)

use decapod::core::data_metering::{
    self, CatalogFieldRule, CommitCorrelationRef, DataGovernancePolicy, FocusUsageRecord,
    MeteringStatus, ResourceCounterInput, ResourceRegressionState, ResourceUnit, SchemaCompatClass,
    SchemaEvolutionSeverity, SchemaFormat, SchemaGateEvidence, SensitivityClass, SinkBinding,
    SinkKind,
};
use decapod::core::epistemic_claims::KnowledgeStatus;
use decapod::core::principal_authz::{
    self, AbacOperator, AbacRule, AuthzDecision, CanonicalRole, CompositionalAuthzPolicy,
    CompositionalAuthzRequest, CredentialKind, DelegationChain, FederationDescriptor,
    FederationProtocol, HierarchicalScope, HumanOrigin, InboundFederationDescriptor,
    JitElevationToken, OutboundFederationClaims, PolicyEffect, PrincipalClass, PrincipalDescriptor,
    RbacBinding, RebacRequirement, RebacTuple, ShortLivedLease,
};
use decapod::core::scorecard::{
    self, MaturityTier, RuleEvidenceInput, RuleVerdictStatus, ScorecardDomain, ScorecardRubric,
    ScorecardRuleSpec,
};
use decapod::core::verification_envelopes::{
    self, AiArtifactKind, AiArtifactNode, AiEvalGateInput, AiLineageManifest, AiLineageVerdict,
    BoundKind, ChaosDrFreshness, ChaosDrReceipt, EvaluatorKind, ExactRelation, FlakeClassification,
    FlakinessReceipt, HardwarePin, MeasurementDirection, MutationFuzzReceipt, PerfBudget,
    PerfMetrics, PerfReceipt, StaleReason, TestRunOutcome, VerificationEnvelopeInput,
    VerificationEnvelopeVerdict,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

const COMMIT_A: &str = "7b806557b89a26ab274cddb01d6ccef0ca4f9630";
const COMMIT_B: &str = "eaab6c60f1111111111111111111111111111111";
const DIGEST_1: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const DIGEST_2: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
const DIGEST_3: &str = "sha256:3333333333333333333333333333333333333333333333333333333333333333";

fn decapod_cmd(cwd: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_decapod"));
    cmd.current_dir(cwd);
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy();
        if ["DECAPOD_", "GIT_", "BUILDKITE", "GITHUB"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            cmd.env_remove(k);
        }
    }
    cmd
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, acc: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .to_string();
            if path.is_dir() {
                acc.insert(format!("{rel}/"), Vec::new());
                walk(base, &path, acc);
            } else {
                acc.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn sample_hw() -> HardwarePin {
    HardwarePin {
        arch: "x86_64".to_string(),
        cpu_model: "epyc-9654".to_string(),
        os: "linux".to_string(),
        kernel_version: "6.8.0".to_string(),
        pinned_digest: DIGEST_1.to_string(),
    }
}

fn sample_agent_principal() -> PrincipalDescriptor {
    PrincipalDescriptor {
        schema_version: principal_authz::PRINCIPAL_CONTRACT_SCHEMA.to_string(),
        principal_id: "agent:wave5-verifier".to_string(),
        class: PrincipalClass::NonHumanAgent,
        human_origin: None,
        issuer: "spiffe://decapod.example.org".to_string(),
        subject: "agent/wave5-verifier".to_string(),
        spiffe_id: Some(
            "spiffe://decapod.example.org/org/acme/repo/decapod/agent/wave5".to_string(),
        ),
        crypto_algorithm: "ml-dsa-65".to_string(),
        public_key_fingerprint: Some(DIGEST_1.to_string()),
        zero_static_keys: true,
        credential_kind: CredentialKind::SpiffeSvid,
        lease: ShortLivedLease {
            lease_id: "lease-w5-01".to_string(),
            issued_at_unix: 1_800_000_000,
            expires_at_unix: 1_800_003_600,
            max_ttl_seconds: 3_600,
        },
        revocation_epoch: 10,
        delegation_chain: Some(DelegationChain {
            delegated_by_human_principal: "human:alice@example.org".to_string(),
            acting_agent_principal: "agent:wave5-verifier".to_string(),
            task_id: "cicd_01m9y8yksqs2krf7".to_string(),
            commit_sha: COMMIT_A.to_string(),
            delegator_revocation_epoch: 10,
            delegated_scopes: BTreeSet::from([
                "deploy.staging".to_string(),
                "repo.read".to_string(),
            ]),
        }),
        attributes: BTreeMap::from([
            ("env".to_string(), "staging".to_string()),
            ("mfa_aal".to_string(), "2".to_string()),
        ]),
    }
}

// ============================================================================
// #2452: Verification Depth Envelopes & AI/ML Artifact Lineage Gates
// ============================================================================

#[test]
fn issue_2452_verification_envelope_full_pass_and_five_state_chaos_freshness() {
    let input = VerificationEnvelopeInput {
        schema_version: verification_envelopes::VERIFICATION_ENVELOPE_SCHEMA.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        flakiness: vec![FlakinessReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string(),
            test_id: "core::replay".to_string(),
            commit_sha: COMMIT_A.to_string(),
            total_runs: 50,
            first_attempt_passes: 50,
            retry_passes: 0,
            failures: 0,
            max_flake_rate_bps: 100,
            base_total_runs: 50,
            base_flake_or_fail_runs: 0,
            claimed_clean_pass: true,
        }],
        mutation_fuzz: Some(MutationFuzzReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA
                .to_string(),
            commit_sha: COMMIT_A.to_string(),
            mutants_generated: 100,
            mutants_killed: 92,
            mutants_survived: 6,
            mutants_timed_out: 2,
            min_kill_rate_bps: 8_500,
            fuzz_executions: 250_000,
            fuzz_corpus_size: 400,
            fuzz_crashes: 0,
            min_fuzz_executions: 100_000,
            corpus_digest: Some(DIGEST_1.to_string()),
        }),
        perf: Some(PerfReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_PERF_SCHEMA.to_string(),
            base_commit_sha: COMMIT_B.to_string(),
            candidate_commit_sha: COMMIT_A.to_string(),
            base_hardware: sample_hw(),
            candidate_hardware: sample_hw(),
            sample_count: 40,
            base_metrics: PerfMetrics {
                p50_latency_us: 1_000,
                p95_latency_us: 2_000,
                p99_latency_us: 4_000,
                rss_kib: 100_000,
                binary_bytes: 20_000_000,
                wasm_bytes: Some(500_000),
                query_count: 10,
            },
            candidate_metrics: PerfMetrics {
                p50_latency_us: 1_020,
                p95_latency_us: 2_050,
                p99_latency_us: 4_100,
                rss_kib: 101_000,
                binary_bytes: 20_100_000,
                wasm_bytes: Some(505_000),
                query_count: 10,
            },
            budget: PerfBudget {
                max_p50_regression_bps: 500,
                max_p95_regression_bps: 500,
                max_p99_regression_bps: 500,
                max_rss_regression_bps: 500,
                max_binary_regression_bps: 500,
                max_wasm_regression_bps: Some(500),
                max_query_regression_bps: 0,
            },
        }),
        chaos_dr: vec![ChaosDrReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_CHAOS_DR_SCHEMA.to_string(),
            drill_id: "dr-primary-failover".to_string(),
            not_applicable: false,
            not_applicable_reason: None,
            current_revision: COMMIT_A.to_string(),
            tested_revision: Some(COMMIT_A.to_string()),
            executed_at_unix: Some(1_800_000_000),
            evaluated_at_unix: 1_800_003_600,
            max_ttl_seconds: 86_400,
            measured_rpo_seconds: Some(15),
            target_rpo_seconds: 60,
            measured_rto_seconds: Some(120),
            target_rto_seconds: 300,
            restored_state_digest: Some(DIGEST_2.to_string()),
            expected_state_digest: Some(DIGEST_2.to_string()),
            counterexample_ref: None,
        }],
    };

    let verdict = verification_envelopes::evaluate_verification_envelope(&input);
    assert_eq!(verdict.overall_status, ChaosDrFreshness::Verified);
    assert!(verdict.violations.is_empty());
    assert!(!verdict.grants_readiness);
    assert_eq!(
        verdict.chaos_dr_results[0].canonical_dr_state,
        "verified_current"
    );

    // Verify all 5 distinct Chaos/DR freshness states never collapse:
    let stale_rev = verification_envelopes::evaluate_chaos_dr(&ChaosDrReceipt {
        tested_revision: Some(COMMIT_B.to_string()),
        ..input.chaos_dr[0].clone()
    });
    assert_eq!(stale_rev.freshness, ChaosDrFreshness::Stale);
    assert_eq!(stale_rev.stale_reason, Some(StaleReason::RevisionDrift));
    assert_eq!(stale_rev.canonical_dr_state, "verified_stale_revision");

    let stale_ttl = verification_envelopes::evaluate_chaos_dr(&ChaosDrReceipt {
        evaluated_at_unix: 1_800_200_000,
        ..input.chaos_dr[0].clone()
    });
    assert_eq!(stale_ttl.freshness, ChaosDrFreshness::Stale);
    assert_eq!(stale_ttl.stale_reason, Some(StaleReason::TtlExpired));
    assert_eq!(stale_ttl.canonical_dr_state, "verified_stale_ttl");

    let failing_ce = verification_envelopes::evaluate_chaos_dr(&ChaosDrReceipt {
        counterexample_ref: Some("trace://split-brain-001".to_string()),
        ..input.chaos_dr[0].clone()
    });
    assert_eq!(failing_ce.freshness, ChaosDrFreshness::Failing);
    assert_eq!(failing_ce.canonical_dr_state, "failed_counterexample");

    let unobserved = verification_envelopes::evaluate_chaos_dr(&ChaosDrReceipt {
        executed_at_unix: None,
        restored_state_digest: None,
        ..input.chaos_dr[0].clone()
    });
    assert_eq!(unobserved.freshness, ChaosDrFreshness::Unobserved);
    assert_eq!(unobserved.canonical_dr_state, "unexecuted");

    let na = verification_envelopes::evaluate_chaos_dr(&ChaosDrReceipt {
        not_applicable: true,
        not_applicable_reason: Some(
            "stateless pure library with zero persistent store".to_string(),
        ),
        ..input.chaos_dr[0].clone()
    });
    assert_eq!(na.freshness, ChaosDrFreshness::NotApplicable);
    assert_eq!(na.canonical_dr_state, "not_applicable");
}

#[test]
fn issue_2452_negative_controls_anti_masking_wilson_regression_and_ai_lineage() {
    // Retry-pass anti-masking + deterministic regression via Wilson CI.
    let reg = verification_envelopes::evaluate_flakiness(&FlakinessReceipt {
        schema_version: verification_envelopes::VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string(),
        test_id: "db::commit_path".to_string(),
        commit_sha: COMMIT_A.to_string(),
        total_runs: 100,
        first_attempt_passes: 40,
        retry_passes: 20,
        failures: 40,
        max_flake_rate_bps: 200,
        base_total_runs: 100,
        base_flake_or_fail_runs: 1,
        claimed_clean_pass: true,
    });
    assert_eq!(reg.outcome, TestRunOutcome::FlakyPassOnRetry);
    assert!(reg.anti_masking_triggered);
    assert_eq!(
        reg.classification,
        FlakeClassification::DeterministicRegression
    );
    assert_eq!(reg.status, ChaosDrFreshness::Failing);

    // AI/ML lineage positive control: pinned artifacts, zero silent routing/auto-promotion,
    // deterministic eval passing + advisory LLM-as-judge kept InferredHypothesized.
    let valid_ai = verification_envelopes::evaluate_ai_lineage(&AiLineageManifest {
        schema_version: verification_envelopes::AI_LINEAGE_SCHEMA.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        silent_model_routing: false,
        auto_promotion_enabled: false,
        artifacts: vec![
            AiArtifactNode {
                artifact_id: "model-v1".to_string(),
                kind: AiArtifactKind::ModelArtifact,
                version_tag: "v2026.12.16-sha7b80".to_string(),
                commit_sha: COMMIT_A.to_string(),
                content_digest: DIGEST_1.to_string(),
                indexed_corpus_digest: None,
                current_corpus_digest: None,
                indexed_embedding_model_digest: None,
                current_embedding_model_digest: None,
            },
            AiArtifactNode {
                artifact_id: "vector-corpus-v1".to_string(),
                kind: AiArtifactKind::VectorIndex,
                version_tag: "v1.0.0".to_string(),
                commit_sha: COMMIT_A.to_string(),
                content_digest: DIGEST_2.to_string(),
                indexed_corpus_digest: Some(DIGEST_3.to_string()),
                current_corpus_digest: Some(DIGEST_3.to_string()),
                indexed_embedding_model_digest: Some(DIGEST_1.to_string()),
                current_embedding_model_digest: Some(DIGEST_1.to_string()),
            },
        ],
        eval_gates: vec![
            AiEvalGateInput {
                gate_id: "deterministic-golden-suite".to_string(),
                evaluator_kind: EvaluatorKind::DeterministicCheck,
                passed_count: 98,
                total_count: 100,
                threshold_bps: 9_500,
                claimed_authoritative: true,
            },
            AiEvalGateInput {
                gate_id: "advisory-llm-judge".to_string(),
                evaluator_kind: EvaluatorKind::LlmAsJudge,
                passed_count: 95,
                total_count: 100,
                threshold_bps: 9_000,
                claimed_authoritative: false,
            },
        ],
    });
    assert_eq!(valid_ai.status, ChaosDrFreshness::Verified);
    assert!(valid_ai.can_satisfy_verified_eval_gate);
    assert!(!valid_ai.grants_readiness);
    assert_eq!(
        valid_ai.eval_gate_verdicts[1].knowledge_status,
        KnowledgeStatus::InferredHypothesized
    );
    assert!(!valid_ai.eval_gate_verdicts[1].can_grant_verified);
}

#[test]
fn issue_2955_exact_perf_flakiness_mutation_eval_limits_and_count_consistency() {
    // 1. Performance fixture (#2452 L174-L214 pattern): 20,199 and 20,200 pass 100 bp max vs 20,000;
    //    20,201 (100.5 bp) MUST fail; 20,001 (0.5 bp) MUST fail under 0 bp budget.
    let make_perf = |base_p50: u64,
                     cand_p50: u64,
                     budget_p50: u32,
                     base_wasm: Option<u64>,
                     cand_wasm: Option<u64>,
                     wasm_budget: Option<u32>| PerfReceipt {
        schema_version: verification_envelopes::VERIFY_ENVELOPE_PERF_SCHEMA.to_string(),
        base_commit_sha: COMMIT_B.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        base_hardware: sample_hw(),
        candidate_hardware: sample_hw(),
        sample_count: 40,
        base_metrics: PerfMetrics {
            p50_latency_us: base_p50,
            p95_latency_us: 2_000,
            p99_latency_us: 4_000,
            rss_kib: 100_000,
            binary_bytes: 20_000_000,
            wasm_bytes: base_wasm,
            query_count: 10,
        },
        candidate_metrics: PerfMetrics {
            p50_latency_us: cand_p50,
            p95_latency_us: 2_000,
            p99_latency_us: 4_000,
            rss_kib: 100_000,
            binary_bytes: 20_000_000,
            wasm_bytes: cand_wasm,
            query_count: 10,
        },
        budget: PerfBudget {
            max_p50_regression_bps: budget_p50,
            max_p95_regression_bps: 500,
            max_p99_regression_bps: 500,
            max_rss_regression_bps: 500,
            max_binary_regression_bps: 500,
            max_wasm_regression_bps: wasm_budget,
            max_query_regression_bps: 0,
        },
    };

    for (cand, expect_pass, expect_rel, expect_display, expect_trunc) in [
        (20_199u64, true, ExactRelation::LessThan, Some(99u32), true),
        (20_200u64, true, ExactRelation::Equal, Some(100u32), false),
        (
            20_201u64,
            false,
            ExactRelation::GreaterThan,
            Some(100u32),
            true,
        ),
    ] {
        let eval =
            verification_envelopes::evaluate_perf(&make_perf(20_000, cand, 100, None, None, None));
        assert_eq!(
            eval.status,
            if expect_pass {
                ChaosDrFreshness::Verified
            } else {
                ChaosDrFreshness::Failing
            },
            "cand={cand}"
        );
        let delta = eval
            .deltas
            .iter()
            .find(|d| d.metric == "p50_latency_us")
            .unwrap();
        assert_eq!(delta.within_budget, expect_pass);
        assert_eq!(delta.base, Some(20_000));
        assert_eq!(delta.candidate, Some(cand));
        assert_eq!(delta.regression_bps, expect_display);
        let cmp = delta.comparison.as_ref().unwrap();
        assert_eq!(cmp.unit, "us");
        assert_eq!(cmp.bound_kind, BoundKind::Maximum);
        assert_eq!(cmp.direction, MeasurementDirection::Regression);
        assert_eq!(cmp.relation, expect_rel);
        assert_eq!(cmp.display_bps_truncated, expect_trunc);
        assert_eq!(cmp.passed, expect_pass);
    }

    // Sub-1-bp positive increase on zero budget fails explicitly.
    let sub_bp =
        verification_envelopes::evaluate_perf(&make_perf(20_000, 20_001, 0, None, None, None));
    assert_eq!(sub_bp.status, ChaosDrFreshness::Failing);
    assert_eq!(sub_bp.deltas[0].regression_bps, Some(0));
    assert!(!sub_bp.deltas[0].within_budget);
    assert_eq!(
        sub_bp.deltas[0].comparison.as_ref().unwrap().relation,
        ExactRelation::GreaterThan
    );

    // Improvement, unchanged, zero baseline (0->0 vs 0->1), out-of-domain budget, and u64::MAX.
    let improved =
        verification_envelopes::evaluate_perf(&make_perf(20_000, 19_500, 0, None, None, None));
    assert_eq!(improved.status, ChaosDrFreshness::Verified);
    assert_eq!(
        improved.deltas[0].comparison.as_ref().unwrap().direction,
        MeasurementDirection::Improvement
    );
    assert_eq!(
        improved.deltas[0].comparison.as_ref().unwrap().relation,
        ExactRelation::ImprovementBelowBaseline
    );

    let zero_eq = verification_envelopes::evaluate_perf(&make_perf(0, 0, 0, None, None, None));
    assert_eq!(zero_eq.status, ChaosDrFreshness::Verified);
    assert_eq!(
        zero_eq.deltas[0].comparison.as_ref().unwrap().relation,
        ExactRelation::EqualToBaseline
    );

    let zero_reg = verification_envelopes::evaluate_perf(&make_perf(0, 1, 100, None, None, None));
    assert_eq!(zero_reg.status, ChaosDrFreshness::Failing);
    assert_eq!(zero_reg.deltas[0].regression_bps, None);
    assert_eq!(
        zero_reg.deltas[0].comparison.as_ref().unwrap().relation,
        ExactRelation::ZeroBaselineRegression
    );

    let out_of_domain_perf =
        verification_envelopes::evaluate_perf(&make_perf(20_000, 19_000, 10_001, None, None, None));
    assert_eq!(out_of_domain_perf.status, ChaosDrFreshness::Failing);
    assert_eq!(
        out_of_domain_perf.deltas[0]
            .comparison
            .as_ref()
            .unwrap()
            .relation,
        ExactRelation::OutOfDomainThreshold
    );
    assert!(
        out_of_domain_perf
            .violations
            .iter()
            .any(|v| v.code == "THRESHOLD_OUT_OF_DOMAIN")
    );

    let u64_max_fail_zero = verification_envelopes::evaluate_perf(&make_perf(
        u64::MAX - 1,
        u64::MAX,
        0,
        None,
        None,
        None,
    ));
    assert_eq!(u64_max_fail_zero.status, ChaosDrFreshness::Failing);
    assert_eq!(
        u64_max_fail_zero.deltas[0]
            .comparison
            .as_ref()
            .unwrap()
            .relation,
        ExactRelation::GreaterThan
    );

    let u64_max_pass_one = verification_envelopes::evaluate_perf(&make_perf(
        u64::MAX - 1,
        u64::MAX,
        1,
        None,
        None,
        None,
    ));
    assert_eq!(u64_max_pass_one.status, ChaosDrFreshness::Verified);
    assert_eq!(
        u64_max_pass_one.deltas[0]
            .comparison
            .as_ref()
            .unwrap()
            .relation,
        ExactRelation::LessThan
    );

    let u64_max_sat =
        verification_envelopes::evaluate_perf(&make_perf(1, u64::MAX, 10_000, None, None, None));
    assert_eq!(u64_max_sat.status, ChaosDrFreshness::Failing);
    assert!(
        u64_max_sat.deltas[0]
            .comparison
            .as_ref()
            .unwrap()
            .display_bps_saturated
    );

    // 2. Optional metric (`wasm_bytes`) vs missing operand vs explicit metric budget.
    let wasm_absent_ok =
        verification_envelopes::evaluate_perf(&make_perf(20_000, 20_000, 100, None, None, None));
    assert_eq!(wasm_absent_ok.status, ChaosDrFreshness::Verified);
    assert!(
        !wasm_absent_ok
            .deltas
            .iter()
            .any(|d| d.metric == "wasm_bytes")
    );

    let wasm_missing_cand = verification_envelopes::evaluate_perf(&make_perf(
        20_000,
        20_000,
        100,
        Some(500_000),
        None,
        None,
    ));
    assert_eq!(wasm_missing_cand.status, ChaosDrFreshness::Failing);
    let wd = wasm_missing_cand
        .deltas
        .iter()
        .find(|d| d.metric == "wasm_bytes")
        .unwrap();
    assert_eq!(wd.base, Some(500_000));
    assert_eq!(wd.candidate, None);
    assert!(!wd.within_budget);
    assert_eq!(
        wd.comparison.as_ref().unwrap().relation,
        ExactRelation::MissingOperand
    );
    assert!(
        wasm_missing_cand
            .violations
            .iter()
            .any(|v| v.code == "MISSING_METRIC_OPERAND")
    );

    let wasm_explicit_budget_both_missing = verification_envelopes::evaluate_perf(&make_perf(
        20_000,
        20_000,
        100,
        None,
        None,
        Some(100),
    ));
    assert_eq!(
        wasm_explicit_budget_both_missing.status,
        ChaosDrFreshness::Failing
    );
    let wd_exp = wasm_explicit_budget_both_missing
        .deltas
        .iter()
        .find(|d| d.metric == "wasm_bytes")
        .unwrap();
    assert_eq!(wd_exp.base, None);
    assert_eq!(wd_exp.candidate, None);
    assert_eq!(wd_exp.budget_bps, 100);
    assert!(!wd_exp.within_budget);
    assert_eq!(
        wd_exp.comparison.as_ref().unwrap().relation,
        ExactRelation::MissingOperand
    );

    // 3. Minimum threshold (mutation kill rate & AI eval gates) + impossible counts never clamp to pass.
    let mut_below = verification_envelopes::evaluate_mutation_fuzz(&MutationFuzzReceipt {
        schema_version: verification_envelopes::VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA.to_string(),
        commit_sha: COMMIT_A.to_string(),
        mutants_generated: 20_000,
        mutants_killed: 16_999,
        mutants_survived: 3_001,
        mutants_timed_out: 0,
        min_kill_rate_bps: 8_500,
        fuzz_executions: 100_000,
        fuzz_corpus_size: 100,
        fuzz_crashes: 0,
        min_fuzz_executions: 100_000,
        corpus_digest: Some(DIGEST_1.to_string()),
    });
    assert_eq!(mut_below.status, ChaosDrFreshness::Failing);
    assert_eq!(
        mut_below.comparison.as_ref().unwrap().relation,
        ExactRelation::LessThan
    );

    let mut_exact = verification_envelopes::evaluate_mutation_fuzz(&MutationFuzzReceipt {
        schema_version: verification_envelopes::VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA.to_string(),
        commit_sha: COMMIT_A.to_string(),
        mutants_generated: 20_000,
        mutants_killed: 17_000,
        mutants_survived: 2_500,
        mutants_timed_out: 100,
        min_kill_rate_bps: 8_500,
        fuzz_executions: 100_000,
        fuzz_corpus_size: 100,
        fuzz_crashes: 0,
        min_fuzz_executions: 100_000,
        corpus_digest: Some(DIGEST_1.to_string()),
    });
    assert_eq!(mut_exact.status, ChaosDrFreshness::Verified);
    assert_eq!(mut_exact.uncovered_mutants, Some(400));
    assert_eq!(
        mut_exact.comparison.as_ref().unwrap().relation,
        ExactRelation::Equal
    );

    // AI eval gate: passed_count > total_count (101 > 100) MUST NOT clamp to 10_000 bps and pass.
    let bad_ai = verification_envelopes::evaluate_ai_lineage(&AiLineageManifest {
        schema_version: verification_envelopes::AI_LINEAGE_SCHEMA.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        silent_model_routing: false,
        auto_promotion_enabled: false,
        artifacts: vec![AiArtifactNode {
            artifact_id: "model-v1".to_string(),
            kind: AiArtifactKind::ModelArtifact,
            version_tag: "v1.0.0".to_string(),
            commit_sha: COMMIT_A.to_string(),
            content_digest: DIGEST_1.to_string(),
            indexed_corpus_digest: None,
            current_corpus_digest: None,
            indexed_embedding_model_digest: None,
            current_embedding_model_digest: None,
        }],
        eval_gates: vec![
            AiEvalGateInput {
                gate_id: "det-impossible".to_string(),
                evaluator_kind: EvaluatorKind::DeterministicCheck,
                passed_count: 101,
                total_count: 100,
                threshold_bps: 9_500,
                claimed_authoritative: true,
            },
            AiEvalGateInput {
                gate_id: "judge-non-auth".to_string(),
                evaluator_kind: EvaluatorKind::LlmAsJudge,
                passed_count: 100,
                total_count: 100,
                threshold_bps: 10_001,
                claimed_authoritative: false,
            },
        ],
    });
    assert_eq!(bad_ai.status, ChaosDrFreshness::Failing);
    assert!(!bad_ai.can_satisfy_verified_eval_gate);
    assert!(!bad_ai.grants_readiness);
    assert_eq!(bad_ai.eval_gate_verdicts[0].pass_rate_bps, None);
    assert!(!bad_ai.eval_gate_verdicts[0].threshold_met);
    assert!(!bad_ai.eval_gate_verdicts[0].can_grant_verified);
    assert_eq!(
        bad_ai.eval_gate_verdicts[0]
            .comparison
            .as_ref()
            .unwrap()
            .relation,
        ExactRelation::InconsistentCounts
    );
    assert_eq!(
        bad_ai.eval_gate_verdicts[1].knowledge_status,
        KnowledgeStatus::InferredHypothesized
    );
    assert!(!bad_ai.eval_gate_verdicts[1].authoritative);
    assert!(!bad_ai.eval_gate_verdicts[1].threshold_met);
    assert!(
        bad_ai
            .violations
            .iter()
            .any(|v| v.code == "INCONSISTENT_EVAL_COUNTS")
    );
    assert!(
        bad_ai
            .violations
            .iter()
            .any(|v| v.code == "THRESHOLD_OUT_OF_DOMAIN")
    );

    // 4. Historical JSON schema without additive `comparison` / `uncovered_mutants` fields remains readable.
    let legacy_verdict_json = json!({
        "schema_version": "decapod.verification-envelope.v1",
        "candidate_commit_sha": COMMIT_A,
        "overall_status": "verified",
        "flakiness_status": "verified",
        "mutation_fuzz_status": "verified",
        "perf_status": "verified",
        "chaos_dr_status": "not_applicable",
        "flakiness_results": [{
            "schema_version": "verify_envelope.flakiness.v1",
            "test_id": "legacy::test",
            "status": "verified",
            "outcome": "clean_pass",
            "classification": "within_budget",
            "observed_flake_rate_bps": 0,
            "wilson_lower_bps": 0,
            "wilson_upper_bps": 713,
            "anti_masking_triggered": false,
            "violations": []
        }],
        "mutation_fuzz_result": {
            "schema_version": "verify_envelope.mutation_fuzz.v1",
            "status": "verified",
            "kill_rate_bps": 9200,
            "violations": []
        },
        "perf_result": {
            "schema_version": "verify_envelope.perf.v1",
            "status": "verified",
            "hardware_pin_matched": true,
            "deltas": [{
                "metric": "p50_latency_us",
                "base": 20000,
                "candidate": 20100,
                "regression_bps": 50,
                "budget_bps": 100,
                "within_budget": true
            }],
            "violations": []
        },
        "chaos_dr_results": [],
        "violations": [],
        "grants_readiness": false,
        "evidence_digest": DIGEST_1
    });
    let parsed_legacy: VerificationEnvelopeVerdict =
        serde_json::from_value(legacy_verdict_json).expect("historical envelope verdict readable");
    assert_eq!(
        parsed_legacy.perf_result.as_ref().unwrap().deltas[0].base,
        Some(20_000)
    );
    assert_eq!(
        parsed_legacy.perf_result.as_ref().unwrap().deltas[0].comparison,
        None
    );
    assert_eq!(
        parsed_legacy
            .mutation_fuzz_result
            .as_ref()
            .unwrap()
            .uncovered_mutants,
        None
    );
}

#[test]
fn issue_2955_cli_and_rpc_preserve_exact_u64_integers_without_float_loss() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Values strictly beyond IEEE-754 f64 53-bit precision (2^53 = 9_007_199_254_740_992)
    // and at u64::MAX boundary must remain exact and distinguishable across JSON CLI & RPC.
    let base_large: u64 = 9_007_199_254_740_992;
    let cand_large: u64 = 9_007_199_254_740_993;
    let payload = VerificationEnvelopeInput {
        schema_version: verification_envelopes::VERIFICATION_ENVELOPE_SCHEMA.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        flakiness: vec![FlakinessReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string(),
            test_id: "core::large_exact".to_string(),
            commit_sha: COMMIT_A.to_string(),
            total_runs: u64::MAX,
            first_attempt_passes: u64::MAX - 1,
            retry_passes: 1,
            failures: 0,
            max_flake_rate_bps: 0,
            base_total_runs: 0,
            base_flake_or_fail_runs: 0,
            claimed_clean_pass: false,
        }],
        mutation_fuzz: None,
        perf: Some(PerfReceipt {
            schema_version: verification_envelopes::VERIFY_ENVELOPE_PERF_SCHEMA.to_string(),
            base_commit_sha: COMMIT_B.to_string(),
            candidate_commit_sha: COMMIT_A.to_string(),
            base_hardware: sample_hw(),
            candidate_hardware: sample_hw(),
            sample_count: 10,
            base_metrics: PerfMetrics {
                p50_latency_us: base_large,
                p95_latency_us: u64::MAX - 1,
                p99_latency_us: 20_000,
                rss_kib: 100_000,
                binary_bytes: 20_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            candidate_metrics: PerfMetrics {
                p50_latency_us: cand_large,
                p95_latency_us: u64::MAX,
                p99_latency_us: 20_201,
                rss_kib: 100_000,
                binary_bytes: 20_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            budget: PerfBudget {
                max_p50_regression_bps: 0,
                max_p95_regression_bps: 1,
                max_p99_regression_bps: 100,
                max_rss_regression_bps: 100,
                max_binary_regression_bps: 100,
                max_wasm_regression_bps: None,
                max_query_regression_bps: 0,
            },
        }),
        chaos_dr: vec![],
    };

    let input_path = root.join("envelope_2955.json");
    fs::write(&input_path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
    let before = snapshot_tree(root);

    // 1. CLI round-trip (`decapod verify-envelope evaluate --input ... --format json`)
    let cli_out = decapod_cmd(root)
        .args([
            "verify-envelope",
            "evaluate",
            "--input",
            input_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        cli_out.status.success(),
        "verify-envelope CLI failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );
    let cli_verdict: VerificationEnvelopeVerdict =
        serde_json::from_slice(&cli_out.stdout).expect("parse CLI verdict");
    assert_eq!(cli_verdict.overall_status, ChaosDrFreshness::Failing);
    assert!(!cli_verdict.grants_readiness);

    let perf_res = cli_verdict.perf_result.as_ref().unwrap();
    let p50 = perf_res
        .deltas
        .iter()
        .find(|d| d.metric == "p50_latency_us")
        .unwrap();
    assert_eq!(p50.base, Some(base_large));
    assert_eq!(p50.candidate, Some(cand_large));
    assert!(!p50.within_budget);
    assert_eq!(
        p50.comparison.as_ref().unwrap().relation,
        ExactRelation::GreaterThan
    );

    let p95 = perf_res
        .deltas
        .iter()
        .find(|d| d.metric == "p95_latency_us")
        .unwrap();
    assert_eq!(p95.base, Some(u64::MAX - 1));
    assert_eq!(p95.candidate, Some(u64::MAX));
    assert!(p95.within_budget);
    assert_eq!(
        p95.comparison.as_ref().unwrap().relation,
        ExactRelation::LessThan
    );

    let p99 = perf_res
        .deltas
        .iter()
        .find(|d| d.metric == "p99_latency_us")
        .unwrap();
    assert!(!p99.within_budget);
    assert_eq!(p99.regression_bps, Some(100));
    assert_eq!(
        p99.comparison.as_ref().unwrap().relation,
        ExactRelation::GreaterThan
    );

    assert_eq!(
        cli_verdict.flakiness_results[0].status,
        ChaosDrFreshness::Failing
    );
    assert_eq!(
        cli_verdict.flakiness_results[0]
            .comparison
            .as_ref()
            .unwrap()
            .denominator,
        Some(u64::MAX)
    );

    // 2. RPC round-trip (`verify.envelope.evaluate`) must produce identical exact verdict.
    let rpc_params = json!({
        "mode": "envelope",
        "payload": payload
    })
    .to_string();
    let rpc_out = decapod_cmd(root)
        .args([
            "rpc",
            "--op",
            "verify.envelope.evaluate",
            "--params",
            &rpc_params,
        ])
        .output()
        .unwrap();
    assert!(
        rpc_out.status.success(),
        "verify.envelope.evaluate RPC failed: {}",
        String::from_utf8_lossy(&rpc_out.stderr)
    );
    let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
    assert_eq!(rpc_json["success"], true);
    let rpc_verdict: VerificationEnvelopeVerdict =
        serde_json::from_value(rpc_json["result"].clone()).unwrap();
    assert_eq!(rpc_verdict, cli_verdict);

    // 3. AI lineage CLI round-trip rejecting passed_count > total_count cleanly.
    let ai_manifest = AiLineageManifest {
        schema_version: verification_envelopes::AI_LINEAGE_SCHEMA.to_string(),
        candidate_commit_sha: COMMIT_A.to_string(),
        silent_model_routing: false,
        auto_promotion_enabled: false,
        artifacts: vec![AiArtifactNode {
            artifact_id: "m1".to_string(),
            kind: AiArtifactKind::ModelArtifact,
            version_tag: "v1.0.0".to_string(),
            commit_sha: COMMIT_A.to_string(),
            content_digest: DIGEST_1.to_string(),
            indexed_corpus_digest: None,
            current_corpus_digest: None,
            indexed_embedding_model_digest: None,
            current_embedding_model_digest: None,
        }],
        eval_gates: vec![AiEvalGateInput {
            gate_id: "det-impossible-cli".to_string(),
            evaluator_kind: EvaluatorKind::DeterministicCheck,
            passed_count: u64::MAX,
            total_count: u64::MAX - 1,
            threshold_bps: 9_000,
            claimed_authoritative: true,
        }],
    };
    let ai_path = root.join("ai_lineage_2955.json");
    fs::write(
        &ai_path,
        serde_json::to_string_pretty(&ai_manifest).unwrap(),
    )
    .unwrap();
    let ai_out = decapod_cmd(root)
        .args([
            "verify-envelope",
            "ai-lineage",
            "--input",
            ai_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(ai_out.status.success());
    let ai_verdict: AiLineageVerdict = serde_json::from_slice(&ai_out.stdout).unwrap();
    assert_eq!(ai_verdict.status, ChaosDrFreshness::Failing);
    assert_eq!(ai_verdict.eval_gate_verdicts[0].passed_count, u64::MAX);
    assert_eq!(ai_verdict.eval_gate_verdicts[0].total_count, u64::MAX - 1);
    assert_eq!(ai_verdict.eval_gate_verdicts[0].pass_rate_bps, None);
    assert!(!ai_verdict.eval_gate_verdicts[0].threshold_met);
    assert!(!ai_verdict.grants_readiness);

    // 4. Fractional floats and integers above u64::MAX are rejected explicitly by CLI deserialization.
    let overflow_json = serde_json::to_string(&payload)
        .unwrap()
        .replace(&cand_large.to_string(), "18446744073709551616");
    let overflow_path = root.join("overflow_2955.json");
    fs::write(&overflow_path, overflow_json).unwrap();
    let overflow_out = decapod_cmd(root)
        .args([
            "verify-envelope",
            "evaluate",
            "--input",
            overflow_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        !overflow_out.status.success(),
        "integers > u64::MAX must be rejected explicitly"
    );
    let overflow_err = String::from_utf8_lossy(&overflow_out.stderr);
    assert!(
        overflow_err.contains("VERIFICATION_ENVELOPE_JSON_INVALID"),
        "expected VERIFICATION_ENVELOPE_JSON_INVALID, got: {overflow_err}"
    );

    let float_json = serde_json::to_string(&payload)
        .unwrap()
        .replace("20201", "20200.5");
    let float_path = root.join("float_2955.json");
    fs::write(&float_path, float_json).unwrap();
    let float_out = decapod_cmd(root)
        .args([
            "verify-envelope",
            "evaluate",
            "--input",
            float_path.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        !float_out.status.success(),
        "floating-point values for exact integer fields must be rejected explicitly"
    );

    // Zero repo mutation (excluding the temporary test inputs we wrote before snapshots).
    let mut after = snapshot_tree(root);
    after.remove("ai_lineage_2955.json");
    after.remove("overflow_2955.json");
    after.remove("float_2955.json");
    assert_eq!(before, after);
}

// ============================================================================
// #2453: Schema Compatibility, Metadata-Only PII/Egress & Neutral Metering
// ============================================================================

#[test]
fn issue_2453_schema_compat_all_five_formats_and_fail_closed_gate() {
    // 1. SQL additive vs breaking lock vs destructive.
    let sql_ok = data_metering::classify_schema_diff(
        SchemaFormat::Sql,
        "CREATE TABLE t (id INT);",
        "CREATE TABLE t (id INT); ALTER TABLE t ADD COLUMN note TEXT; CREATE INDEX CONCURRENTLY idx_t_note ON t(note);",
        &SchemaGateEvidence::default(),
    );
    assert_eq!(sql_ok.compat_class, SchemaCompatClass::AdditiveSafe);
    assert!(sql_ok.gate_admitted);

    let sql_lock = data_metering::classify_schema_diff(
        SchemaFormat::Sql,
        "CREATE TABLE t (id INT);",
        "CREATE TABLE t (id INT); CREATE INDEX idx_lock ON t(id);",
        &SchemaGateEvidence::default(),
    );
    assert_eq!(sql_lock.compat_class, SchemaCompatClass::BreakingWireOrLock);
    assert!(!sql_lock.gate_admitted);

    // Admitted only when approval + backup + expand-contract obligation are all supplied.
    let sql_admitted = data_metering::classify_schema_diff(
        SchemaFormat::Sql,
        "CREATE TABLE t (id INT);",
        "CREATE TABLE t (id INT); ALTER TABLE t DROP COLUMN id;",
        &SchemaGateEvidence {
            approval_digest: Some(DIGEST_1.to_string()),
            backup_receipt_digest: Some(DIGEST_2.to_string()),
            expand_contract_obligation_id: Some("obl-expand-contract-42".to_string()),
        },
    );
    assert_eq!(
        sql_admitted.severity,
        SchemaEvolutionSeverity::DestructiveDataLoss
    );
    assert!(sql_admitted.gate_admitted);
    assert!(!sql_admitted.grants_readiness);

    // 2. JSON Schema new required field -> BreakingWireOrLock.
    let json_break = data_metering::classify_schema_diff(
        SchemaFormat::JsonSchema,
        r#"{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}"#,
        r#"{"type":"object","properties":{"id":{"type":"string"},"org":{"type":"string"}},"required":["id","org"]}"#,
        &SchemaGateEvidence::default(),
    );
    assert_eq!(
        json_break.compat_class,
        SchemaCompatClass::BreakingWireOrLock
    );
    assert!(!json_break.gate_admitted);

    // 3. OpenAPI 3.x removed path -> BreakingWireOrLock.
    let oa_break = data_metering::classify_schema_diff(
        SchemaFormat::OpenApi3,
        r#"{"openapi":"3.1.0","paths":{"/v1/items":{"get":{}}}}"#,
        r#"{"openapi":"3.1.0","paths":{}}"#,
        &SchemaGateEvidence::default(),
    );
    assert_eq!(oa_break.compat_class, SchemaCompatClass::BreakingWireOrLock);

    // 4. GraphQL removed field -> BreakingWireOrLock.
    let gql_break = data_metering::classify_schema_diff(
        SchemaFormat::GraphQl,
        "type User {\n  id: ID!\n  handle: String\n}",
        "type User {\n  id: ID!\n}",
        &SchemaGateEvidence::default(),
    );
    assert_eq!(
        gql_break.compat_class,
        SchemaCompatClass::BreakingWireOrLock
    );

    // 5. Malformed schema -> UnknownRequiresReview (fail-closed without approval).
    let unknown = data_metering::classify_schema_diff(
        SchemaFormat::JsonSchema,
        "{not json",
        "{also not json",
        &SchemaGateEvidence::default(),
    );
    assert_eq!(
        unknown.compat_class,
        SchemaCompatClass::UnknownRequiresReview
    );
    assert!(!unknown.gate_admitted);
}

#[test]
fn issue_2453_pii_egress_zero_row_sampling_and_neutral_metering_honesty() {
    // Disabling zero_row_sampling or adding wildcard egress MUST fail closed.
    let bad_policy = DataGovernancePolicy {
        zero_row_sampling: false,
        fields: vec![CatalogFieldRule {
            field_name: "ssn_number".to_string(),
            sensitivity: SensitivityClass::Pii,
            retention_days: None,
            erasure_required: false,
            log_allowed: false,
        }],
        allowed_egress_hosts: vec!["*.example.org".to_string()],
    };
    let report = data_metering::audit_data_governance(
        &bad_policy,
        &["ssn_number".to_string(), "unlisted_api_key".to_string()],
        &[SinkBinding {
            sink_id: "stderr".to_string(),
            kind: SinkKind::Log,
            target_host: None,
            emitted_fields: vec!["ssn_number".to_string()],
        }],
    );
    assert!(!report.row_sampling_performed);
    assert!(!report.passed);
    for code in [
        "ROW_SAMPLING_FORBIDDEN",
        "WILDCARD_EGRESS_FORBIDDEN",
        "RESTRICTED_FIELD_MISSING_RETENTION",
        "PII_PHI_ERASURE_POLICY_REQUIRED",
        "UNCLASSIFIED_SENSITIVE_FIELD",
        "SENSITIVE_FIELD_LOG_TAINT",
    ] {
        assert!(
            report.violations.iter().any(|v| v.code == code),
            "missing violation {code}"
        );
    }

    // Metering: unobserved counter carrying a numeric value is refused; FOCUS ingestion & regression check preserve exact integers.
    let bad_meter = data_metering::build_resource_metering_report(
        CommitCorrelationRef {
            commit_sha: COMMIT_A.to_string(),
            branch: Some("agent/w5/test".to_string()),
            tag: None,
            iac_apply_ref: Some("tf-apply-901".to_string()),
        },
        &[ResourceCounterInput {
            metric_name: "gpu_millis".to_string(),
            unit: ResourceUnit::CpuMillis,
            status: MeteringStatus::Unobserved,
            value: Some(0),
            denominator: None,
            source_label: None,
        }],
    );
    assert!(
        bad_meter
            .violations
            .iter()
            .any(|v| v.code == "UNOBSERVED_COUNTER_HAS_VALUE")
    );
    assert_eq!(bad_meter.counters[0].value, None);

    let base_focus = data_metering::ingest_focus_usage_records(
        CommitCorrelationRef {
            commit_sha: COMMIT_B.to_string(),
            branch: Some("master".to_string()),
            tag: Some("v0.193.1".to_string()),
            iac_apply_ref: None,
        },
        &[
            FocusUsageRecord {
                resource_id: "ci-runner-pool".to_string(),
                service_category: "compute".to_string(),
                consumed_unit: "vcpu-seconds".to_string(),
                consumed_quantity_micros: Some(1_000_000),
                denominator: Some(10),
                incomplete: false,
            },
            FocusUsageRecord {
                resource_id: "unobserved-queue".to_string(),
                service_category: "messaging".to_string(),
                consumed_unit: "ops".to_string(),
                consumed_quantity_micros: None,
                denominator: None,
                incomplete: false,
            },
        ],
    );
    let cand_focus = data_metering::ingest_focus_usage_records(
        CommitCorrelationRef {
            commit_sha: COMMIT_A.to_string(),
            branch: Some("agent/w5/test".to_string()),
            tag: None,
            iac_apply_ref: Some("iac-42".to_string()),
        },
        &[
            FocusUsageRecord {
                resource_id: "ci-runner-pool".to_string(),
                service_category: "compute".to_string(),
                consumed_unit: "vcpu-seconds".to_string(),
                consumed_quantity_micros: Some(1_350_000),
                denominator: Some(10),
                incomplete: false,
            },
            FocusUsageRecord {
                resource_id: "unobserved-queue".to_string(),
                service_category: "messaging".to_string(),
                consumed_unit: "ops".to_string(),
                consumed_quantity_micros: None,
                denominator: None,
                incomplete: false,
            },
        ],
    );
    assert!(base_focus.vendor_neutral);
    let reg = data_metering::check_resource_regression(&base_focus, &cand_focus, 1_000);
    assert_eq!(
        reg.overall_state,
        ResourceRegressionState::RegressionDetected
    );
    assert_eq!(
        reg.metrics
            .iter()
            .find(|m| m.metric_name == "focus:compute:ci-runner-pool")
            .unwrap()
            .delta_bps,
        Some(3_500)
    );
    assert_eq!(
        reg.metrics
            .iter()
            .find(|m| m.metric_name == "focus:messaging:unobserved-queue")
            .unwrap()
            .state,
        ResourceRegressionState::Unobserved
    );
}

// ============================================================================
// #2456: Principal Contracts, Compositional RBAC/ABAC/ReBAC & Federation
// ============================================================================

#[test]
fn issue_2456_principal_authz_compositional_jit_and_bidirectional_federation() {
    let agent = sample_agent_principal();
    let scope = HierarchicalScope {
        org: "acme".to_string(),
        unit: Some("platform".to_string()),
        repo: Some("decapod".to_string()),
        environment: Some("staging".to_string()),
        ..Default::default()
    };

    // Full compositional RBAC + ABAC + ReBAC Allow.
    let allow_req = CompositionalAuthzRequest {
        principal: agent.clone(),
        action: "deploy.staging".to_string(),
        target_scope: scope.clone(),
        now_unix: 1_800_000_500,
        request_attributes: BTreeMap::new(),
        jit_elevation: None,
        policy: CompositionalAuthzPolicy {
            schema_version: principal_authz::AUTHZ_POLICY_SCHEMA.to_string(),
            min_valid_revocation_epoch: 10,
            revoked_principals: BTreeSet::new(),
            rbac_bindings: vec![RbacBinding {
                binding_id: "b-sre".to_string(),
                principal_id: agent.principal_id.clone(),
                role: CanonicalRole::EnvironmentSreOperator,
                scope: HierarchicalScope {
                    org: "acme".to_string(),
                    repo: Some("decapod".to_string()),
                    ..Default::default()
                },
                actions: BTreeSet::from(["deploy.staging".to_string()]),
                effect: PolicyEffect::Allow,
            }],
            abac_rules: vec![AbacRule {
                rule_id: "mfa-aal2".to_string(),
                attribute_key: "mfa_aal".to_string(),
                operator: AbacOperator::GteU64,
                expected_values: vec!["2".to_string()],
                on_mismatch: PolicyEffect::Deny,
            }],
            rebac_tuples: vec![
                RebacTuple {
                    subject: agent.principal_id.clone(),
                    relation: "member_of".to_string(),
                    object: "team:release-ops".to_string(),
                },
                RebacTuple {
                    subject: "team:release-ops".to_string(),
                    relation: "deployer".to_string(),
                    object: "env:staging".to_string(),
                },
            ],
            required_rebac: vec![RebacRequirement {
                relation: "deployer".to_string(),
                object: "env:staging".to_string(),
            }],
        },
    };
    let allow_verdict = principal_authz::evaluate_compositional_authz(&allow_req);
    assert_eq!(allow_verdict.decision, AuthzDecision::Allow);
    assert!(
        allow_verdict.rbac_satisfied
            && allow_verdict.abac_satisfied
            && allow_verdict.rebac_satisfied
    );

    // RequiresHumanAuthority -> AbstainRequiresAuthority when no JIT token is present.
    let mut abstain_req = allow_req.clone();
    abstain_req.policy.rbac_bindings[0].effect = PolicyEffect::RequiresHumanAuthority;
    let abstain_verdict = principal_authz::evaluate_compositional_authz(&abstain_req);
    assert_eq!(
        abstain_verdict.decision,
        AuthzDecision::AbstainRequiresAuthority
    );

    // Peer-approved JIT elevation satisfies RequiresHumanAuthority with mandatory post-action audit.
    let mut jit_req = abstain_req.clone();
    jit_req.jit_elevation = Some(JitElevationToken {
        token_id: "jit-01".to_string(),
        principal_id: agent.principal_id.clone(),
        elevated_role: CanonicalRole::EnvironmentSreOperator,
        target_scope: scope.clone(),
        reason: "Emergency staging rollback for incident #991".to_string(),
        peer_approver_principal_id: "human:bob@example.org".to_string(),
        issued_at_unix: 1_800_000_000,
        expires_at_unix: 1_800_001_800,
        max_ttl_seconds: 1_800,
        post_action_audit_receipt_required: true,
    });
    let jit_verdict = principal_authz::evaluate_compositional_authz(&jit_req);
    assert_eq!(jit_verdict.decision, AuthzDecision::Allow);
    assert!(jit_verdict.jit_elevation_applied);
    assert!(jit_verdict.post_action_audit_required);

    // Self-approved JIT MUST fail closed!
    let mut self_jit = jit_req.clone();
    self_jit
        .jit_elevation
        .as_mut()
        .unwrap()
        .peer_approver_principal_id = agent.principal_id.clone();
    let self_jit_verdict = principal_authz::evaluate_compositional_authz(&self_jit);
    assert_eq!(self_jit_verdict.decision, AuthzDecision::Deny);
    assert!(
        self_jit_verdict
            .violations
            .iter()
            .any(|v| v.code == "JIT_SELF_APPROVAL_FORBIDDEN")
    );

    // Delegation scope escalation MUST fail closed!
    let mut escalate_req = allow_req.clone();
    escalate_req.action = "prod.delete".to_string();
    let esc_verdict = principal_authz::evaluate_compositional_authz(&escalate_req);
    assert_eq!(esc_verdict.decision, AuthzDecision::Deny);
    assert!(
        esc_verdict
            .violations
            .iter()
            .any(|v| v.code == "DELEGATION_SCOPE_ESCALATION")
    );

    // Separation of duties: ZeroDataDirectoryAdmin cannot read source.
    let mut human_admin = PrincipalDescriptor {
        schema_version: principal_authz::PRINCIPAL_CONTRACT_SCHEMA.to_string(),
        principal_id: "human:dir-admin@example.org".to_string(),
        class: PrincipalClass::Human,
        human_origin: Some(HumanOrigin::FederatedIdpScim),
        issuer: "https://idp.example.org".to_string(),
        subject: "dir-admin".to_string(),
        spiffe_id: None,
        crypto_algorithm: "ed25519".to_string(),
        public_key_fingerprint: Some(DIGEST_1.to_string()),
        zero_static_keys: true,
        credential_kind: CredentialKind::OidcJwt,
        lease: ShortLivedLease {
            lease_id: "lease-human-1".to_string(),
            issued_at_unix: 1_800_000_000,
            expires_at_unix: 1_800_003_600,
            max_ttl_seconds: 3_600,
        },
        revocation_epoch: 10,
        delegation_chain: None,
        attributes: BTreeMap::new(),
    };
    let sod_req = CompositionalAuthzRequest {
        principal: human_admin.clone(),
        action: "source.read".to_string(),
        target_scope: scope.clone(),
        now_unix: 1_800_000_500,
        request_attributes: BTreeMap::new(),
        jit_elevation: None,
        policy: CompositionalAuthzPolicy {
            schema_version: principal_authz::AUTHZ_POLICY_SCHEMA.to_string(),
            min_valid_revocation_epoch: 10,
            revoked_principals: BTreeSet::new(),
            rbac_bindings: vec![RbacBinding {
                binding_id: "b-dir-admin".to_string(),
                principal_id: human_admin.principal_id.clone(),
                role: CanonicalRole::ZeroDataDirectoryAdmin,
                scope: HierarchicalScope {
                    org: "acme".to_string(),
                    ..Default::default()
                },
                actions: BTreeSet::from(["source.read".to_string()]),
                effect: PolicyEffect::Allow,
            }],
            abac_rules: vec![],
            rebac_tuples: vec![],
            required_rebac: vec![],
        },
    };
    let sod_verdict = principal_authz::evaluate_compositional_authz(&sod_req);
    assert_eq!(sod_verdict.decision, AuthzDecision::Deny);
    assert!(
        sod_verdict
            .violations
            .iter()
            .any(|v| v.code == "ROLE_SEPARATION_VIOLATION")
    );

    // Bridge to compositional_authority::ActorGrant marks expired/revoked principal revoked=true.
    human_admin.revocation_epoch = 1;
    let invalid_res =
        principal_authz::validate_principal(&human_admin, 1_800_000_500, 10, &BTreeSet::new());
    let grant = principal_authz::principal_to_actor_grant(
        &human_admin,
        &invalid_res,
        principal_authz::ActorGrantScope {
            repo_id: "repo-1".to_string(),
            tenant_id: "tenant-1".to_string(),
            ..Default::default()
        },
    );
    assert!(grant.revoked);

    // Bidirectional Federation: valid outbound SPIFFE/OIDC & secret-leaking inbound refused.
    let outbound = FederationDescriptor::Outbound(OutboundFederationClaims {
        protocol: FederationProtocol::Spiffe,
        principal_id: agent.principal_id.clone(),
        delegating_human_id: Some("human:alice@example.org".to_string()),
        decapod_task_id: "cicd_01m9y8yksqs2krf7".to_string(),
        repo_id: "DecapodLabs/decapod".to_string(),
        commit_sha: COMMIT_A.to_string(),
        branch: "agent/w5/test".to_string(),
        tag: None,
        approval_digest: Some(DIGEST_1.to_string()),
        spiffe_id: agent.spiffe_id.clone(),
        audience: "https://target.example.org".to_string(),
        issued_at_unix: 1_800_000_000,
        expires_at_unix: 1_800_000_600,
        max_ttl_seconds: 900,
    });
    let out_res = principal_authz::validate_federation_descriptor(&outbound, 1_800_000_100);
    assert!(out_res.valid);
    assert!(out_res.zero_static_secrets_verified);

    let leaky_inbound = FederationDescriptor::Inbound(InboundFederationDescriptor {
        protocol: FederationProtocol::Oidc,
        issuer: "https://idp.example.org".to_string(),
        audience: "decapod".to_string(),
        subject: "alice".to_string(),
        groups: BTreeSet::from(["eng".to_string()]),
        attributes: BTreeMap::from([("client_secret".to_string(), "sk-super-secret".to_string())]),
        issued_at_unix: 1_800_000_000,
        expires_at_unix: 1_800_003_600,
        trust_anchor_digest: DIGEST_1.to_string(),
        scim_directory_id: Some("scim-01".to_string()),
    });
    let inb_res = principal_authz::validate_federation_descriptor(&leaky_inbound, 1_800_000_100);
    assert!(!inb_res.valid);
    assert!(!inb_res.zero_static_secrets_verified);
    assert!(
        inb_res
            .violations
            .iter()
            .any(|v| v.code == "STATIC_SECRET_IN_FEDERATION_FORBIDDEN")
    );
}

// ============================================================================
// #2459: Maturity Scorecards & End-to-End Black-Box Zero-Write CLI/RPC Proofs
// ============================================================================

#[test]
fn issue_2459_scorecard_all_platinum_vs_zero_denominator_honesty() {
    let rubric = scorecard::default_production_readiness_rubric();
    let all_pass: Vec<RuleEvidenceInput> = rubric
        .rules
        .iter()
        .map(|r| RuleEvidenceInput {
            rule_id: r.rule_id.clone(),
            status: RuleVerdictStatus::Passed,
            evidence_digest: Some(DIGEST_1.to_string()),
            evidence_ref: Some(format!("proof://{}", r.rule_id)),
            detail: Some("verified".to_string()),
        })
        .collect();
    let full = scorecard::evaluate_scorecard(&rubric, &all_pass, Some(MaturityTier::Platinum));
    assert_eq!(full.overall_tier, MaturityTier::Platinum);
    assert_eq!(
        full.overall_ratio.display,
        format!("{}/{}", rubric.rules.len(), rubric.rules.len())
    );
    assert_eq!(full.overall_ratio.basis_points, Some(10_000));
    assert!(full.policy_decision.as_ref().unwrap().meets_minimum_tier);
    assert!(!full.grants_readiness);
    assert!(!full.policy_decision.as_ref().unwrap().grants_readiness);

    // All rules NotApplicable => empty denominator => "unobserved (0/0)" and basis_points = None.
    let all_na: Vec<RuleEvidenceInput> = rubric
        .rules
        .iter()
        .map(|r| RuleEvidenceInput {
            rule_id: r.rule_id.clone(),
            status: RuleVerdictStatus::NotApplicable,
            evidence_digest: None,
            evidence_ref: None,
            detail: Some("n/a".to_string()),
        })
        .collect();
    let na_report = scorecard::evaluate_scorecard(&rubric, &all_na, None);
    assert_eq!(na_report.overall_tier, MaturityTier::Unobserved);
    assert_eq!(na_report.overall_ratio.display, "unobserved (0/0)");
    assert_eq!(na_report.overall_ratio.basis_points, None);
    assert!(!na_report.grants_readiness);

    // Custom rubric with stale rule caps group below target tier (never counts as passed).
    let custom = ScorecardRubric {
        schema_version: scorecard::SCORECARD_RUBRIC_SCHEMA_VERSION.to_string(),
        rubric_id: "custom-stale-check".to_string(),
        version: "1.0.0".to_string(),
        overlay_source: None,
        rules: vec![ScorecardRuleSpec {
            rule_id: "dr.stale".to_string(),
            domain: ScorecardDomain::DrChaosFreshness,
            required_tier: MaturityTier::Bronze,
            title: "DR Freshness".to_string(),
            description: "Fresh DR drill".to_string(),
            remediation_hint: "Re-run DR drill".to_string(),
        }],
    };
    let stale_rep = scorecard::evaluate_scorecard(
        &custom,
        &[RuleEvidenceInput {
            rule_id: "dr.stale".to_string(),
            status: RuleVerdictStatus::Stale,
            evidence_digest: Some(DIGEST_1.to_string()),
            evidence_ref: None,
            detail: Some("TTL expired".to_string()),
        }],
        Some(MaturityTier::Bronze),
    );
    assert_eq!(stale_rep.overall_tier, MaturityTier::Unobserved);
    assert_eq!(stale_rep.overall_ratio.display, "0/1");
    assert!(
        !stale_rep
            .policy_decision
            .as_ref()
            .unwrap()
            .meets_minimum_tier
    );
    assert!(!stale_rep.grants_readiness);
}

#[test]
fn wave5_blackbox_cli_and_rpc_surfaces_are_strictly_zero_write() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Write minimal read-only fixture files (no .decapod/data/).
    fs::create_dir_all(root.join(".decapod/managed/specs")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[proof.required_profile]\nid = \"decapod.pr-readiness.v1\"\n",
    )
    .unwrap();
    fs::write(
        root.join(".decapod/data-catalog.toml"),
        "zero_row_sampling = true\nallowed_egress_hosts = [\"api.example.org\"]\n[[fields]]\nfield_name = \"email\"\nsensitivity = \"pii\"\nretention_days = 30\nerasure_required = true\nlog_allowed = false\n",
    )
    .unwrap();
    for spec in [
        "INTENT.md",
        "ARCHITECTURE.md",
        "INTERFACES.md",
        "SECURITY.md",
    ] {
        fs::write(
            root.join(".decapod/managed/specs").join(spec),
            format!("# {spec}\nFixture content.\n"),
        )
        .unwrap();
    }
    fs::write(root.join(".decapod/managed/.manifest.json"), "{}").unwrap();

    // Fixture inputs for CLI commands.
    let before_sql = root.join("before.sql");
    let after_sql = root.join("after.sql");
    fs::write(&before_sql, "CREATE TABLE items (id INT);").unwrap();
    fs::write(
        &after_sql,
        "CREATE TABLE items (id INT); ALTER TABLE items ADD COLUMN title TEXT;",
    )
    .unwrap();

    let before_snapshot = snapshot_tree(root);

    // 1. CLI `decapod scorecard evaluate` & `rubric` & `explain`
    let sc_out = decapod_cmd(root)
        .args(["scorecard", "evaluate", "--format", "json"])
        .output()
        .unwrap();
    assert!(
        sc_out.status.success(),
        "scorecard evaluate failed: {}",
        String::from_utf8_lossy(&sc_out.stderr)
    );
    let sc_json: Value = serde_json::from_slice(&sc_out.stdout).unwrap();
    assert_eq!(sc_json["schema_version"], "decapod.scorecard.v1");
    assert_eq!(sc_json["grants_readiness"], false);
    assert_eq!(sc_json["overall_tier"], "unobserved");

    let rub_out = decapod_cmd(root)
        .args(["scorecard", "rubric", "--format", "json"])
        .output()
        .unwrap();
    assert!(rub_out.status.success());
    let rub_json: Value = serde_json::from_slice(&rub_out.stdout).unwrap();
    assert_eq!(rub_json["schema_version"], "decapod.scorecard-rubric.v1");

    // 2. CLI `decapod data-gov schema-diff` & `classify`
    let diff_out = decapod_cmd(root)
        .args([
            "data-gov",
            "schema-diff",
            "--schema-format",
            "sql",
            "--before",
            before_sql.to_str().unwrap(),
            "--after",
            after_sql.to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(diff_out.status.success());
    let diff_json: Value = serde_json::from_slice(&diff_out.stdout).unwrap();
    assert_eq!(diff_json["compat_class"], "additive_safe");
    assert_eq!(diff_json["gate_admitted"], true);

    let cls_out = decapod_cmd(root)
        .args([
            "data-gov",
            "classify",
            "--fields",
            "email,status",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(cls_out.status.success());
    let cls_json: Value = serde_json::from_slice(&cls_out.stdout).unwrap();
    assert_eq!(cls_json["row_sampling_performed"], false);
    assert_eq!(cls_json["passed"], true);

    // 3. RPC `observe.scorecard`
    let rpc_sc = decapod_cmd(root)
        .args(["rpc", "--op", "observe.scorecard", "--params", "{}"])
        .output()
        .unwrap();
    assert!(
        rpc_sc.status.success(),
        "observe.scorecard RPC failed: {}",
        String::from_utf8_lossy(&rpc_sc.stderr)
    );
    let rpc_sc_json: Value = serde_json::from_slice(&rpc_sc.stdout).unwrap();
    assert_eq!(rpc_sc_json["success"], true);
    assert_eq!(
        rpc_sc_json["result"]["schema_version"],
        "decapod.scorecard.v1"
    );
    assert_eq!(rpc_sc_json["result"]["grants_readiness"], false);

    // 4. RPC `observe.resource_accounting`
    let meter_params = json!({
        "mode": "record",
        "correlation": { "commit_sha": COMMIT_A, "branch": "agent/w5" },
        "counters": [{
            "metric_name": "ci_seconds",
            "unit": "ci_runner_seconds",
            "status": "unobserved"
        }]
    })
    .to_string();
    let rpc_meter = decapod_cmd(root)
        .args([
            "rpc",
            "--op",
            "observe.resource_accounting",
            "--params",
            &meter_params,
        ])
        .output()
        .unwrap();
    assert!(rpc_meter.status.success());
    let rpc_meter_json: Value = serde_json::from_slice(&rpc_meter.stdout).unwrap();
    assert_eq!(rpc_meter_json["success"], true);
    assert_eq!(
        rpc_meter_json["result"]["counters"][0]["status"],
        "unobserved"
    );
    assert!(
        rpc_meter_json["result"]["counters"][0]
            .get("value")
            .is_none()
    );

    // 5. RPC `verify.envelope.evaluate` (AI lineage negative control)
    let ai_params = json!({
        "mode": "ai_lineage",
        "payload": {
            "schema_version": "decapod.ai-lineage.v1",
            "candidate_commit_sha": COMMIT_A,
            "silent_model_routing": true,
            "auto_promotion_enabled": false,
            "artifacts": [],
            "eval_gates": []
        }
    })
    .to_string();
    let rpc_ai = decapod_cmd(root)
        .args([
            "rpc",
            "--op",
            "verify.envelope.evaluate",
            "--params",
            &ai_params,
        ])
        .output()
        .unwrap();
    assert!(rpc_ai.status.success());
    let rpc_ai_json: Value = serde_json::from_slice(&rpc_ai.stdout).unwrap();
    assert_eq!(rpc_ai_json["success"], true);
    assert_eq!(rpc_ai_json["result"]["status"], "failing");

    // 6. RPC `identity.authz.evaluate` (static key refusal on non-human principal)
    let mut bad_agent = sample_agent_principal();
    bad_agent.zero_static_keys = false;
    bad_agent.credential_kind = CredentialKind::StaticApiKey;
    let id_params = json!({
        "mode": "principal",
        "principal": bad_agent,
        "now_unix": 1_800_000_100u64,
        "min_valid_revocation_epoch": 10u64
    })
    .to_string();
    let rpc_id = decapod_cmd(root)
        .args([
            "rpc",
            "--op",
            "identity.authz.evaluate",
            "--params",
            &id_params,
        ])
        .output()
        .unwrap();
    assert!(rpc_id.status.success());
    let rpc_id_json: Value = serde_json::from_slice(&rpc_id.stdout).unwrap();
    assert_eq!(rpc_id_json["success"], true);
    assert_eq!(rpc_id_json["result"]["valid"], false);

    // 7. Strict zero-write invariant: fixture tree is byte-for-byte identical, no .decapod/data created.
    let after_snapshot = snapshot_tree(root);
    assert_eq!(
        before_snapshot, after_snapshot,
        "read-only Wave 5 CLI and RPC commands MUST NOT mutate repository files or initialize .decapod/data"
    );
    assert!(!root.join(".decapod/data").exists());
}
