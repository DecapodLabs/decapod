//! Comprehensive end-to-end integration and negative-control suite for Wave 6
//! (24m–36m open-source roadmap pillars: #2460, #2461, #2462, #2463).
//!
//! Exercises both library APIs and the real compiled `decapod` binary across CLI
//! and RPC surfaces, including physically zero-write guarantees and adversarial
//! negative controls.

use decapod::core::counterfactual_sim::{
    COUNTERFACTUAL_EPISTEMIC_LABEL, HistoricalRegressionPrior, ProposedMutation,
    ProposedMutationKind, RiskTier, SIMULATION_REPORT_SCHEMA, SimulationRequest,
    compute_report_sha256, simulate_counterfactual, verify_simulation_report,
};
use decapod::core::formal_proof::{
    CausalInvariantBinding, FORMAL_PROOF_SCHEMA, FormalCommitAnchor, FormalProofArtifact,
    FormalProofScope, FormalProverKind, FormalVerificationContext, FormalVerificationOutcome,
    GitHashAlgorithm, GuardedFileDigest, ProverToolMetadata, VerifyLaneClass, parse_kani_output,
    parse_lean_output, parse_property_symbolic_output, parse_tla_tlc_output, parse_verus_output,
    seal_formal_proof_artifact, sha256_prefixed, verify_formal_proof,
};
use decapod::core::interop::{builtin_manifest, validate_manifest};
use decapod::core::maintenance_program::{
    HumanEscalationCondition, MAINTENANCE_PROGRAM_SCHEMA, MANDATORY_VALIDATE_PROOF_LANE,
    MaintenanceBudget, MaintenanceCandidateProposal, MaintenanceCausalLineage, MaintenanceDecision,
    MaintenanceExecutionState, MaintenanceProgramClass, MaintenanceProgramContract,
    MaintenanceTriggerPredicate, evaluate_maintenance_candidate,
};
use decapod::core::pq_archival_seal::{
    ARCHIVAL_SEAL_SCHEMA, ArchivalRenewalReason, ClassicalSignatureAlg, CustodySigningKey,
    DEFAULT_RETENTION_HORIZON_YEARS, DualGitCommitAnchor, FEDERATED_ATTESTATION_SCHEMA,
    GovernanceRecordKind, HybridCustodySuite, ObservedEnforcementLayerState, OfflineTrustPolicy,
    PostQuantumKemAlg, PostQuantumSignatureAlg, PublishAttestationInput, SECONDS_PER_YEAR,
    ScopeConflictStatus, VerificationLayerState, adjudicate_conflicting_issuers,
    append_archival_renewal, append_archival_renewal_with_governance, create_archival_custody_seal,
    issue_authority_succession_certificate, publish_federated_attestation,
    sign_archival_governance_record, sign_issuer_policy_statement, verify_archival_seal_offline,
    verify_federated_attestation_offline,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut map = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let rel = entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            map.insert(rel, fs::read(entry.path()).unwrap());
        }
    }
    map
}

fn build_maintenance_contract(class: MaintenanceProgramClass) -> MaintenanceProgramContract {
    let trigger = match class {
        MaintenanceProgramClass::CveRemediation => MaintenanceTriggerPredicate::CveReachable {
            cve_id: "CVE-2026-99901".to_string(),
            package: "tls-core".to_string(),
            min_cvss_tenths: 81,
            require_reachable_call_path: true,
        },
        MaintenanceProgramClass::FlakyTestQuarantineAndFix => {
            MaintenanceTriggerPredicate::FlakeRateExceeded {
                test_pattern: "tests::sync::*".to_string(),
                flake_rate_threshold_bps: 300,
                min_sample_runs: 25,
            }
        }
        MaintenanceProgramClass::IacDriftReconciliation => {
            MaintenanceTriggerPredicate::IacDrifted {
                stack_prefix: "infra/terraform".to_string(),
                require_plan_digest: true,
            }
        }
        MaintenanceProgramClass::PqCryptoMigration => {
            MaintenanceTriggerPredicate::CbomClassicalCrypto {
                deprecated_algorithms: vec!["RSA-2048".to_string()],
                target_pq_suite: "Ed25519+ML-DSA-65+SLH-DSA".to_string(),
            }
        }
    };
    let mut proof_lanes = BTreeSet::new();
    proof_lanes.insert(MANDATORY_VALIDATE_PROOF_LANE.to_string());
    let mut escalations = BTreeSet::new();
    escalations.insert(HumanEscalationCondition::ProtectedPathTouched);
    escalations.insert(HumanEscalationCondition::CircuitBreakerTripped);
    escalations.insert(HumanEscalationCondition::StaleBaselineDetected);
    escalations.insert(HumanEscalationCondition::BreakingSchemaOrApiChange);
    escalations.insert(HumanEscalationCondition::SecurityOrCryptoPolicyChange);
    escalations.insert(HumanEscalationCondition::BlastRadiusExceeded);

    MaintenanceProgramContract {
        schema: MAINTENANCE_PROGRAM_SCHEMA.to_string(),
        program_id: format!("wave6-{}", class.as_str()),
        class,
        trigger,
        allowed_path_prefixes: vec![
            "src/crypto".to_string(),
            "infra/terraform".to_string(),
            "tests/sync".to_string(),
        ],
        forbidden_path_prefixes: vec![
            ".decapod/config.toml".to_string(),
            ".github/workflows".to_string(),
        ],
        budget: MaintenanceBudget {
            max_tokens: 500_000,
            max_compute_ms: 900_000,
            max_cost_microcredits: 10_000_000,
            max_concurrent_worktrees: 4,
            max_concurrent_prs: 2,
            max_files_touched: 8,
            max_lines_changed: 400,
            max_blast_radius_bps: 4_500,
            max_retries_per_target: 3,
            max_consecutive_validation_failures: 2,
            max_baseline_age_secs: 3_600,
        },
        required_proof_lanes: proof_lanes,
        escalation_conditions: escalations,
        auto_merged: false,
        require_decapod_validate: true,
    }
}

fn build_maintenance_state() -> MaintenanceExecutionState {
    MaintenanceExecutionState {
        tokens_spent: 50_000,
        compute_ms_spent: 60_000,
        cost_microcredits_spent: 500_000,
        active_worktrees: 1,
        active_prs: 0,
        consecutive_validation_failures: 0,
        previous_attempt_number: 0,
        baseline_commit_sha: "1".repeat(40),
        current_accepted_base_sha: "1".repeat(40),
        baseline_captured_unix: 1_797_380_000,
        now_unix: 1_797_380_500,
    }
}

fn build_maintenance_candidate() -> MaintenanceCandidateProposal {
    MaintenanceCandidateProposal {
        target_id: "maint-target-01".to_string(),
        attempt_number: 1,
        proposed_paths: vec!["src/crypto/hybrid.rs".to_string()],
        estimated_tokens: 40_000,
        estimated_compute_ms: 45_000,
        estimated_cost_microcredits: 300_000,
        estimated_lines_changed: 120,
        estimated_blast_radius_bps: 1_800,
        auto_merged: false,
        breaking_schema_or_api_change: false,
        security_or_crypto_policy_change: false,
        decapod_validate_passed: true,
        lineage: MaintenanceCausalLineage {
            trigger_observation_id: "obs-cve-2026-99901".to_string(),
            trigger_observation_sha256: format!("sha256:{}", "a".repeat(64)),
            generated_todo_id: "secu_01wave6test".to_string(),
            candidate_branch: "agent/maint-runner/secu_01wave6test-remediate".to_string(),
            candidate_commit_sha: "2".repeat(40),
            candidate_pr_ref: Some("pr/2500".to_string()),
            validation_receipt_sha256: Some(format!("sha256:{}", "b".repeat(64))),
        },
    }
}

fn build_formal_artifact(
    prover: FormalProverKind,
    hash_alg: GitHashAlgorithm,
    guarded_path: &str,
    guarded_bytes: &[u8],
    outcome: FormalVerificationOutcome,
) -> (FormalProofArtifact, FormalVerificationContext) {
    let commit = match hash_alg {
        GitHashAlgorithm::Sha1 => "a".repeat(40),
        GitHashAlgorithm::Sha256 => "a".repeat(64),
    };
    let tree = match hash_alg {
        GitHashAlgorithm::Sha1 => "b".repeat(40),
        GitHashAlgorithm::Sha256 => "b".repeat(64),
    };
    let file_digest = sha256_prefixed(guarded_bytes);
    let mut artifact = FormalProofArtifact {
        schema: FORMAL_PROOF_SCHEMA.to_string(),
        lane_class: VerifyLaneClass::FormalProof,
        proof_id: format!("formal-{}", prover.as_str()),
        anchor: FormalCommitAnchor {
            repo_id: "repo:decapodlabs/decapod".to_string(),
            commit_sha: commit.clone(),
            hash_alg,
            tree_sha: tree,
            branch: Some("master".to_string()),
            tag: Some("v0.193.1".to_string()),
        },
        prover: ProverToolMetadata {
            prover,
            tool_name: prover.as_str().to_string(),
            tool_version: "1.2.3".to_string(),
            tool_binary_sha256: format!("sha256:{}", "c".repeat(64)),
            spec_or_model_path: "formal/custody.tla".to_string(),
            spec_or_model_sha256: format!("sha256:{}", "d".repeat(64)),
            timeout_secs: 90,
            elapsed_ms: 1_250,
        },
        scope: FormalProofScope::Unbounded,
        invariants: vec![CausalInvariantBinding {
            invariant_id: "inv:exclusive-custody".to_string(),
            causal_graph_node_id: "cg:invariant:exclusive-custody".to_string(),
            description: "At most one active exclusive actor holds a task lease".to_string(),
            guarded_files: vec![GuardedFileDigest {
                path: guarded_path.to_string(),
                sha256: file_digest.clone(),
            }],
        }],
        declared_assumptions: vec!["Atomic SQLite transaction isolation".to_string()],
        reported_outcome: outcome,
        solver_exit_code: Some(0),
        timed_out: matches!(outcome, FormalVerificationOutcome::SolverTimeout),
        solver_available: !matches!(outcome, FormalVerificationOutcome::SolverUnavailable),
        admitted_holes_detected: false,
        counterexample: None,
        grants_validation_or_release_readiness: false,
        artifact_sha256: String::new(),
    };
    seal_formal_proof_artifact(&mut artifact).unwrap();

    let mut digests = BTreeMap::new();
    digests.insert(guarded_path.to_string(), file_digest);
    let ctx = FormalVerificationContext {
        expected_repo_id: "repo:decapodlabs/decapod".to_string(),
        expected_commit_sha: commit,
        expected_hash_alg: hash_alg,
        current_file_digests: digests,
    };
    (artifact, ctx)
}

fn build_attestation_input() -> PublishAttestationInput {
    let mut disclosed = BTreeMap::new();
    disclosed.insert("cbom_pq_ready".to_string(), json!(true));
    disclosed.insert(
        "sbom_sha256".to_string(),
        json!(format!("sha256:{}", "1".repeat(64))),
    );
    disclosed.insert(
        "formal_proof_ids".to_string(),
        json!(["formal-kani", "formal-tla_plus"]),
    );
    let mut redacted = BTreeMap::new();
    redacted.insert(
        "internal_trajectory_root".to_string(),
        format!("sha256:{}", "2".repeat(64)),
    );
    PublishAttestationInput {
        attestation_id: "att-wave6-001".to_string(),
        issuer_org_id: "org:decapodlabs".to_string(),
        subject: DualGitCommitAnchor {
            repo_id: "repo:decapodlabs/decapod".to_string(),
            sha1_commit: Some("a".repeat(40)),
            sha256_commit: Some("f".repeat(64)),
            tree_sha256: format!("sha256:{}", "3".repeat(64)),
        },
        issued_at_unix: 1_797_380_000,
        disclosed_claims: disclosed,
        redacted_claim_digests: redacted,
        hybrid_suite: HybridCustodySuite::default_archival_suite(),
        pq_key_id: "pq-mldsa65-root-2026".to_string(),
        pq_public_key_sha256: format!("sha256:{}", "4".repeat(64)),
        pq_backup_key_id: Some("pq-slhdsa-root-2026".to_string()),
        pq_backup_public_key_sha256: Some(format!("sha256:{}", "5".repeat(64))),
    }
}

#[test]
fn issue_2460_counterfactual_simulation_zero_write_and_negative_controls() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("src/auth_gate.rs"),
        "pub fn authorize() -> bool { true }\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("src/router.rs"),
        "use crate::auth_gate;\npub fn route() { let _ = auth_gate::authorize(); }\n",
    )
    .unwrap();

    // Snapshot entire repository tree before simulation (no .decapod/data exists!).
    let before = snapshot_tree(dir.path());

    let patch = "\
diff --git a/src/auth_gate.rs b/src/auth_gate.rs
--- a/src/auth_gate.rs
+++ b/src/auth_gate.rs
@@ -1 +1,2 @@
-pub fn authorize() -> bool { true }
+pub fn authorize_v2() -> bool { true }
diff --git a/migrations/0010_users.sql b/migrations/0010_users.sql
--- /dev/null
+++ b/migrations/0010_users.sql
@@ -0,0 +1,2 @@
+ALTER TABLE users ADD COLUMN role TEXT NOT NULL;
+DROP COLUMN legacy_flag;
diff --git a/infra/iam.tf b/infra/iam.tf
--- /dev/null
+++ b/infra/iam.tf
@@ -0,0 +1 @@
+actions = [\"*\"]
";
    let patch_file = tempfile::NamedTempFile::new().unwrap();
    fs::write(patch_file.path(), patch).unwrap();

    // 1. CLI `decapod observe simulate --dir <tmp> --patch <patch>`
    let out = Command::new(decapod_bin())
        .current_dir(dir.path())
        .args([
            "observe",
            "simulate",
            "--dir",
            dir.path().to_str().unwrap(),
            "--patch",
            patch_file.path().to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "observe simulate failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: decapod::core::counterfactual_sim::SimulationReport =
        serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report.schema, SIMULATION_REPORT_SCHEMA);
    assert_eq!(report.epistemic_label, COUNTERFACTUAL_EPISTEMIC_LABEL);
    assert!(!report.authoritative);
    assert!(!report.grants_readiness);
    assert!(!report.bypasses_decapod_validate);
    assert!(!report.mutates_repository);
    assert!(!report.unobserved_disclosures.is_empty());
    assert_eq!(report.risk_delta.risk_tier, RiskTier::Critical);
    assert!(
        report
            .blast_radius
            .transitive_intra_repo_dependents
            .contains(&"src/router.rs".to_string())
    );
    assert!(verify_simulation_report(&report).valid);

    // 2. RPC `inquisition.simulate` executes cleanly with zero repo writes.
    let rpc_params = serde_json::to_string(&json!({
        "scan_workspace": true,
        "request": SimulationRequest {
            proposed_mutations: vec![ProposedMutation {
                path: "Cargo.toml".to_string(),
                kind: ProposedMutationKind::DependencyBump,
                diff_excerpt: Some("+ring = \"0.17\"".to_string()),
                added_lines: 1,
                removed_lines: 0,
                cross_repo_consumers: vec!["external-cli-consumer".to_string()],
            }],
            current_scorecard_tier: Some("gold".to_string()),
            historical_priors: vec![HistoricalRegressionPrior {
                component_prefix: "Cargo.toml".to_string(),
                historical_regression_bps: 1_600,
                sample_count: 10,
                expected_resource_delta_bps: 120,
            }],
            ..Default::default()
        }
    }))
    .unwrap();
    let rpc_out = Command::new(decapod_bin())
        .current_dir(dir.path())
        .args([
            "rpc",
            "--op",
            "inquisition.simulate",
            "--params",
            &rpc_params,
        ])
        .output()
        .unwrap();
    assert!(
        rpc_out.status.success(),
        "inquisition.simulate RPC failed: {}",
        String::from_utf8_lossy(&rpc_out.stderr)
    );
    let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
    assert_eq!(rpc_json["success"], true);
    assert_eq!(rpc_json["result"]["authoritative"], false);
    assert_eq!(rpc_json["result"]["grants_readiness"], false);
    assert_eq!(rpc_json["result"]["bypasses_decapod_validate"], false);
    assert_eq!(rpc_json["result"]["mutates_repository"], false);
    assert_eq!(
        rpc_json["result"]["epistemic_label"],
        COUNTERFACTUAL_EPISTEMIC_LABEL
    );

    // Physically zero-write assertion: repository tree is 100% byte-identical and no .decapod created!
    let after = snapshot_tree(dir.path());
    assert_eq!(
        before, after,
        "counterfactual simulation mutated repository!"
    );
    assert!(!dir.path().join(".decapod").exists());

    // 3. Negative control: forged `grants_readiness=true` report is refused by CLI & library.
    let mut forged = report;
    forged.grants_readiness = true;
    forged.report_sha256 = compute_report_sha256(&forged).unwrap();
    let forged_file = tempfile::NamedTempFile::new().unwrap();
    fs::write(forged_file.path(), serde_json::to_vec(&forged).unwrap()).unwrap();
    let verify_out = Command::new(decapod_bin())
        .args([
            "observe",
            "simulate-verify",
            "--report",
            forged_file.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!verify_out.status.success());
    let stderr_and_stdout = format!(
        "{}{}",
        String::from_utf8_lossy(&verify_out.stdout),
        String::from_utf8_lossy(&verify_out.stderr)
    );
    assert!(stderr_and_stdout.contains("SIMULATION_READINESS_VIOLATION"));

    // 4. Negative control: empty unobserved_disclosures refused.
    let mut no_disclosures = simulate_counterfactual(None, &SimulationRequest::default()).unwrap();
    no_disclosures.unobserved_disclosures.clear();
    no_disclosures.report_sha256 = compute_report_sha256(&no_disclosures).unwrap();
    let v = verify_simulation_report(&no_disclosures);
    assert!(!v.valid);
    assert!(
        v.violations
            .iter()
            .any(|m| m.contains("SIMULATION_MISSING_DISCLOSURES"))
    );
}

#[test]
fn issue_2461_autonomous_maintenance_programs_and_negative_controls() {
    let state = build_maintenance_state();
    let candidate = build_maintenance_candidate();

    // 1. All 4 maintenance program classes evaluate cleanly.
    for class in [
        MaintenanceProgramClass::CveRemediation,
        MaintenanceProgramClass::FlakyTestQuarantineAndFix,
        MaintenanceProgramClass::IacDriftReconciliation,
        MaintenanceProgramClass::PqCryptoMigration,
    ] {
        let contract = build_maintenance_contract(class);
        let verdict = evaluate_maintenance_candidate(&contract, &state, &candidate).unwrap();
        assert_eq!(
            verdict.decision,
            MaintenanceDecision::AdmitForCandidateExecution
        );
        assert!(!verdict.auto_merged);
        assert!(verdict.decapod_validate_required);
        assert!(verdict.can_promote_to_pr);
    }

    // 2. Negative control: auto_merged=true on contract or candidate refused.
    let mut bad_contract = build_maintenance_contract(MaintenanceProgramClass::CveRemediation);
    bad_contract.auto_merged = true;
    let v_auto_c = evaluate_maintenance_candidate(&bad_contract, &state, &candidate).unwrap();
    assert_eq!(v_auto_c.decision, MaintenanceDecision::DenyPolicyViolation);
    assert!(
        v_auto_c
            .violations
            .iter()
            .any(|v| v.contains("MAINTENANCE_AUTO_MERGE_FORBIDDEN"))
    );

    // 3. Negative control: path escape & forbidden path denied.
    let contract = build_maintenance_contract(MaintenanceProgramClass::PqCryptoMigration);
    let mut escape = candidate.clone();
    escape.proposed_paths = vec!["src/crypto/../../secrets.env".to_string()];
    let v_escape = evaluate_maintenance_candidate(&contract, &state, &escape).unwrap();
    assert_eq!(v_escape.decision, MaintenanceDecision::DenyPolicyViolation);
    assert!(
        v_escape
            .violations
            .iter()
            .any(|v| v.contains("MAINTENANCE_PATH_ESCAPE_DENIED"))
    );

    let mut forbidden = candidate.clone();
    forbidden.proposed_paths = vec![".decapod/config.toml".to_string()];
    let v_forbid = evaluate_maintenance_candidate(&contract, &state, &forbidden).unwrap();
    assert_eq!(v_forbid.decision, MaintenanceDecision::DenyPolicyViolation);
    assert!(
        v_forbid
            .violations
            .iter()
            .any(|v| v.contains("MAINTENANCE_FORBIDDEN_PATH_DENIED"))
    );

    // 4. Negative control: consecutive validation failures circuit breaker.
    let mut tripped = state.clone();
    tripped.consecutive_validation_failures = 2;
    let v_cb = evaluate_maintenance_candidate(&contract, &tripped, &candidate).unwrap();
    assert_eq!(v_cb.decision, MaintenanceDecision::PauseCircuitBreaker);
    assert!(v_cb.circuit_breaker_tripped);
    assert!(!v_cb.can_promote_to_pr);

    // 5. Negative control: stale baseline SHA diverges -> circuit breaker pause.
    let mut stale = state.clone();
    stale.current_accepted_base_sha = "9".repeat(40);
    let v_stale = evaluate_maintenance_candidate(&contract, &stale, &candidate).unwrap();
    assert_eq!(v_stale.decision, MaintenanceDecision::PauseCircuitBreaker);
    assert!(v_stale.circuit_breaker_tripped);

    // 6. Negative control: budget overflow (u128 cost) & non-monotonic retry rejected.
    let mut over_budget = candidate.clone();
    over_budget.estimated_cost_microcredits = 10_000_000;
    over_budget.attempt_number = 0;
    let v_bud = evaluate_maintenance_candidate(&contract, &state, &over_budget).unwrap();
    assert_eq!(v_bud.decision, MaintenanceDecision::DenyPolicyViolation);
    assert!(
        v_bud
            .violations
            .iter()
            .any(|v| v.contains("MAINTENANCE_BUDGET_EXCEEDED"))
    );
    assert!(
        v_bud
            .violations
            .iter()
            .any(|v| v.contains("MAINTENANCE_RETRY_CEILING_EXCEEDED"))
    );

    // 7. CLI & RPC end-to-end check (`decapod govern maintenance evaluate` + `maintenance.evaluate`).
    let prog_f = tempfile::NamedTempFile::new().unwrap();
    let state_f = tempfile::NamedTempFile::new().unwrap();
    let cand_f = tempfile::NamedTempFile::new().unwrap();
    fs::write(prog_f.path(), serde_json::to_vec(&contract).unwrap()).unwrap();
    fs::write(state_f.path(), serde_json::to_vec(&state).unwrap()).unwrap();
    fs::write(cand_f.path(), serde_json::to_vec(&candidate).unwrap()).unwrap();

    let cli_out = Command::new(decapod_bin())
        .args([
            "govern",
            "maintenance",
            "evaluate",
            "--program",
            prog_f.path().to_str().unwrap(),
            "--state",
            state_f.path().to_str().unwrap(),
            "--candidate",
            cand_f.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        cli_out.status.success(),
        "maintenance CLI failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );

    let rpc_params = serde_json::to_string(&json!({
        "contract": contract,
        "state": state,
        "candidate": candidate,
    }))
    .unwrap();
    let rpc_out = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "maintenance.evaluate",
            "--params",
            &rpc_params,
        ])
        .output()
        .unwrap();
    assert!(rpc_out.status.success());
    let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
    assert_eq!(
        rpc_json["result"]["decision"],
        "admit_for_candidate_execution"
    );
    assert_eq!(rpc_json["result"]["auto_merged"], false);
}

#[test]
fn issue_2462_formal_verification_lane_honesty_and_drift_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("src/core")).unwrap();
    let guarded_path = "src/core/custody_fsm.rs";
    let original_bytes = b"pub fn transition(owner: &str) -> bool { !owner.is_empty() }\n";
    fs::write(dir.path().join(guarded_path), original_bytes).unwrap();

    // 1. All 5 prover kinds + SHA-1 and SHA-256 commit anchors.
    for (prover, alg) in [
        (FormalProverKind::Kani, GitHashAlgorithm::Sha1),
        (FormalProverKind::TlaPlus, GitHashAlgorithm::Sha256),
        (FormalProverKind::Verus, GitHashAlgorithm::Sha1),
        (FormalProverKind::Lean, GitHashAlgorithm::Sha256),
        (FormalProverKind::PropertySymbolic, GitHashAlgorithm::Sha1),
    ] {
        let (artifact, ctx) = build_formal_artifact(
            prover,
            alg,
            guarded_path,
            original_bytes,
            FormalVerificationOutcome::ProofObligationDischarged,
        );
        let verdict = verify_formal_proof(&artifact, &ctx).unwrap();
        assert!(verdict.valid);
        assert!(verdict.discharged);
        assert_eq!(verdict.lane_class, VerifyLaneClass::FormalProof);
        assert!(!verdict.grants_validation_or_release_readiness);
    }

    // 2. Reference prover parsers & counterexample ingestion into core::counterexample.
    let (kani_out, kani_cx) = parse_kani_output(
        "VERIFICATION:- FAILED\nStatus: FAILURE\nFailed Checks: overflow",
        "",
        Some(1),
        false,
        true,
        "inv:no-overflow",
    );
    assert_eq!(kani_out, FormalVerificationOutcome::CounterexampleFound);
    let bounded_cx = kani_cx.unwrap().to_bounded_counterexample_input().unwrap();
    assert!(bounded_cx.input_digest.starts_with("sha256:"));

    let (tlc_timeout, _) = parse_tla_tlc_output("", "", None, true, true, "inv:liveness");
    assert_eq!(tlc_timeout, FormalVerificationOutcome::SolverTimeout);
    assert!(!tlc_timeout.is_discharged());

    let (verus_unavail, _) = parse_verus_output("", "", None, false, false, "inv:safety");
    assert_eq!(verus_unavail, FormalVerificationOutcome::SolverUnavailable);
    assert!(!verus_unavail.is_discharged());

    let (lean_sorry, has_holes) = parse_lean_output(
        "",
        "",
        "theorem custody_safe : True := by sorry",
        Some(0),
        false,
        true,
    );
    assert!(has_holes);
    assert_eq!(lean_sorry, FormalVerificationOutcome::Unproven);

    let (prop_cx_out, prop_cx) = parse_property_symbolic_output(
        "Test failed: minimal failing input: x = 0",
        "",
        Some(101),
        false,
        true,
        "inv:nonzero",
    );
    assert_eq!(prop_cx_out, FormalVerificationOutcome::CounterexampleFound);
    assert!(prop_cx.is_some());

    // 3. CLI `decapod govern formal verify` succeeds on unchanged guarded file,
    //    then AUTOMATICALLY invalidates to `unproven` when the guarded file mutates on disk!
    let (artifact, ctx) = build_formal_artifact(
        FormalProverKind::Kani,
        GitHashAlgorithm::Sha256,
        guarded_path,
        original_bytes,
        FormalVerificationOutcome::ProofObligationDischarged,
    );
    let art_file = tempfile::NamedTempFile::new().unwrap();
    fs::write(art_file.path(), serde_json::to_vec(&artifact).unwrap()).unwrap();

    let ok_out = Command::new(decapod_bin())
        .args([
            "govern",
            "formal",
            "verify",
            "--artifact",
            art_file.path().to_str().unwrap(),
            "--dir",
            dir.path().to_str().unwrap(),
            "--hash-alg",
            "sha256",
        ])
        .output()
        .unwrap();
    assert!(
        ok_out.status.success(),
        "formal verify should pass on unchanged guarded file: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );

    // Mutate guarded file on disk -> proof must automatically invalidate to `unproven`!
    fs::write(
        dir.path().join(guarded_path),
        b"pub fn transition(_owner: &str) -> bool { true }\n",
    )
    .unwrap();
    let drift_out = Command::new(decapod_bin())
        .args([
            "govern",
            "formal",
            "verify",
            "--artifact",
            art_file.path().to_str().unwrap(),
            "--dir",
            dir.path().to_str().unwrap(),
            "--hash-alg",
            "sha256",
        ])
        .output()
        .unwrap();
    assert!(!drift_out.status.success());
    let drift_json: Value = serde_json::from_slice(&drift_out.stdout).unwrap();
    assert_eq!(drift_json["effective_outcome"], "unproven");
    assert_eq!(drift_json["invalidated_by_file_drift"], true);
    assert_eq!(drift_json["discharged"], false);

    // 4. RPC `verify.lane.formal` refuses timeout/unavailable conflated with discharged.
    let mut forged_timeout = artifact;
    forged_timeout.timed_out = true;
    seal_formal_proof_artifact(&mut forged_timeout).unwrap();
    let rpc_params = serde_json::to_string(&json!({
        "artifact": forged_timeout,
        "context": ctx,
    }))
    .unwrap();
    let rpc_out = Command::new(decapod_bin())
        .args(["rpc", "--op", "verify.lane.formal", "--params", &rpc_params])
        .output()
        .unwrap();
    assert!(rpc_out.status.success());
    let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
    assert_eq!(rpc_json["result"]["valid"], false);
    assert_eq!(rpc_json["result"]["discharged"], false);
    assert_eq!(rpc_json["result"]["effective_outcome"], "solver_timeout");
}

#[test]
fn issue_2463_federated_pq_attestation_and_30_year_archival_seal_offline() {
    let key_y0 = CustodySigningKey::from_seed("ed25519-2026", &[7u8; 32]).unwrap();
    let key_y10 = CustodySigningKey::from_seed("ed25519-2036", &[8u8; 32]).unwrap();
    let key_y20 = CustodySigningKey::from_seed("ed25519-2046", &[9u8; 32]).unwrap();

    let input = build_attestation_input();
    let envelope = publish_federated_attestation(&input, &key_y0).unwrap();
    assert_eq!(envelope.schema, FEDERATED_ATTESTATION_SCHEMA);

    let mut seal = create_archival_custody_seal(
        "seal-30yr-wave6",
        envelope.clone(),
        DEFAULT_RETENTION_HORIZON_YEARS,
        1_797_380_000,
    )
    .unwrap();
    assert_eq!(seal.schema, ARCHIVAL_SEAL_SCHEMA);
    let genesis_payload = seal.genesis_payload_sha256.clone();

    // Year +10: Algorithm migration (ML-DSA-65 -> ML-DSA-87 + SLH-DSA-SHAKE-256f + ML-KEM-1024).
    let suite_y10 = HybridCustodySuite {
        classical_alg: ClassicalSignatureAlg::Ed25519,
        pq_signature_alg: PostQuantumSignatureAlg::MlDsa87,
        pq_archival_backup_alg: Some(PostQuantumSignatureAlg::SlhDsaShake256f),
        pq_kem_alg: Some(PostQuantumKemAlg::MlKem1024),
        fips_references: vec![
            "FIPS-203".to_string(),
            "FIPS-204".to_string(),
            "FIPS-205".to_string(),
        ],
    };
    append_archival_renewal(
        &mut seal,
        1_797_380_000 + 10 * SECONDS_PER_YEAR,
        ArchivalRenewalReason::AlgorithmMigration,
        suite_y10.clone(),
        &key_y10,
        "pq-mldsa87-2036",
        format!("sha256:{}", "6".repeat(64)),
    )
    .unwrap();

    // Year +20: Key rotation & scheduled rollover preserving untouched genesis_payload_sha256.
    append_archival_renewal(
        &mut seal,
        1_797_380_000 + 20 * SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_y10,
        &key_y20,
        "pq-mldsa87-2046",
        format!("sha256:{}", "7".repeat(64)),
    )
    .unwrap();
    assert_eq!(seal.genesis_payload_sha256, genesis_payload);
    assert_eq!(seal.renewal_chain.len(), 2);

    let mut trusted = BTreeMap::new();
    trusted.insert("ed25519-2026".to_string(), key_y0.public_key_hex());
    trusted.insert("ed25519-2036".to_string(), key_y10.public_key_hex());
    trusted.insert("ed25519-2046".to_string(), key_y20.public_key_hex());
    let policy = OfflineTrustPolicy {
        trusted_ed25519_keys: trusted,
        expected_repo_id: Some("repo:decapodlabs/decapod".to_string()),
        expected_commit_sha: Some("f".repeat(64)),
        require_fips205_archival_backup: true,
        ..OfflineTrustPolicy::default()
    };

    // 1. Offline library verification passes cleanly.
    let verdict = verify_archival_seal_offline(&seal, &policy);
    assert!(verdict.valid, "violations: {:?}", verdict.violations);
    assert!(verdict.offline_verified);
    assert!(verdict.classical_ed25519_verified);
    assert!(verdict.pq_descriptors_verified);
    assert!(verdict.merkle_selective_disclosure_verified);
    assert!(verdict.genesis_payload_preserved);
    assert_eq!(verdict.renewal_chain_length, 2);

    // 2. CLI `decapod attest verify-upstream` + RPC `attest.verify_upstream` pass completely offline.
    let seal_file = tempfile::NamedTempFile::new().unwrap();
    let policy_file = tempfile::NamedTempFile::new().unwrap();
    fs::write(seal_file.path(), serde_json::to_vec(&seal).unwrap()).unwrap();
    fs::write(policy_file.path(), serde_json::to_vec(&policy).unwrap()).unwrap();

    let cli_out = Command::new(decapod_bin())
        .args([
            "attest",
            "verify-upstream",
            "--artifact",
            seal_file.path().to_str().unwrap(),
            "--policy",
            policy_file.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        cli_out.status.success(),
        "attest verify-upstream failed: {}",
        String::from_utf8_lossy(&cli_out.stderr)
    );

    let rpc_params = serde_json::to_string(&json!({
        "archival_seal": seal,
        "policy": policy,
    }))
    .unwrap();
    let rpc_out = Command::new(decapod_bin())
        .args([
            "rpc",
            "--op",
            "attest.verify_upstream",
            "--params",
            &rpc_params,
        ])
        .output()
        .unwrap();
    assert!(rpc_out.status.success());
    let rpc_json: Value = serde_json::from_slice(&rpc_out.stdout).unwrap();
    assert_eq!(rpc_json["result"]["valid"], true);
    assert_eq!(rpc_json["result"]["renewal_chain_length"], 2);

    // 3. Negative control: private claim leakage refused during publish.
    let mut leaky = build_attestation_input();
    leaky
        .disclosed_claims
        .insert("private_source".to_string(), json!("fn secret() {}"));
    let leak_err = publish_federated_attestation(&leaky, &key_y0).unwrap_err();
    assert!(
        leak_err
            .to_string()
            .contains("ATTESTATION_PRIVATE_CLAIM_LEAK_REFUSED")
    );

    // 4. Negative control: untrusted issuer key rejected.
    let mut wrong_trust = policy.clone();
    wrong_trust
        .trusted_ed25519_keys
        .insert("ed25519-2026".to_string(), "0".repeat(64));
    let v_untrusted = verify_federated_attestation_offline(&envelope, &wrong_trust);
    assert!(!v_untrusted.valid);
    assert!(
        v_untrusted
            .violations
            .iter()
            .any(|v| v.contains("ATTESTATION_UNTRUSTED_ISSUER_KEY"))
    );

    // 5. Negative control: genesis payload mutation inside renewal link detected fail-closed.
    let mut tampered_genesis = seal.clone();
    tampered_genesis.renewal_chain[1].preserved_genesis_payload_sha256 =
        format!("sha256:{}", "e".repeat(64));
    let v_gen = verify_archival_seal_offline(&tampered_genesis, &policy);
    assert!(!v_gen.valid);
    assert!(!v_gen.genesis_payload_preserved);
    assert!(
        v_gen
            .violations
            .iter()
            .any(|v| v.contains("ARCHIVAL_GENESIS_PAYLOAD_MUTATED"))
    );

    // 6. Negative control: CLI `decapod attest publish --seal` + `decapod attest renew` round-trip.
    let in_file = tempfile::NamedTempFile::new().unwrap();
    let pub_out = tempfile::NamedTempFile::new().unwrap();
    let ren_out = tempfile::NamedTempFile::new().unwrap();
    fs::write(in_file.path(), serde_json::to_vec(&input).unwrap()).unwrap();

    let pub_cmd = Command::new(decapod_bin())
        .args([
            "attest",
            "publish",
            "--input",
            in_file.path().to_str().unwrap(),
            "--seal",
            "--retention-years",
            "30",
            "--out",
            pub_out.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        pub_cmd.status.success(),
        "attest publish failed: {}",
        String::from_utf8_lossy(&pub_cmd.stderr)
    );

    let ren_cmd = Command::new(decapod_bin())
        .args([
            "attest",
            "renew",
            "--seal",
            pub_out.path().to_str().unwrap(),
            "--reason",
            "algorithm-migration",
            "--pq-alg",
            "slh-dsa-shake-256f",
            "--pq-public-key-sha256",
            &format!("sha256:{}", "8".repeat(64)),
            "--out",
            ren_out.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ren_cmd.status.success(),
        "attest renew failed: {}",
        String::from_utf8_lossy(&ren_cmd.stderr)
    );

    let ver_cmd = Command::new(decapod_bin())
        .args([
            "attest",
            "verify-upstream",
            "--artifact",
            ren_out.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        ver_cmd.status.success(),
        "verify renewed seal failed: {}",
        String::from_utf8_lossy(&ver_cmd.stderr)
    );
}

#[test]
fn wave6_rpc_ops_registered_in_interop_manifest_and_capabilities() {
    let manifest = builtin_manifest();
    validate_manifest(&manifest).expect("builtin interop manifest must remain valid");
    for op in [
        "inquisition.simulate",
        "maintenance.evaluate",
        "verify.lane.formal",
        "attest.verify_upstream",
    ] {
        let cap = manifest
            .capabilities
            .iter()
            .find(|c| c.id == format!("rpc:{op}"))
            .unwrap_or_else(|| panic!("missing rpc capability for {op}"));
        let mapping = cap.implementation.as_ref().unwrap();
        assert!(mapping.read_only, "{op} must be read_only");
        assert!(!mapping.session_required, "{op} must not require session");
    }

    let caps_out = Command::new(decapod_bin())
        .args(["capabilities", "--format", "json"])
        .output()
        .unwrap();
    assert!(caps_out.status.success());
    let caps_text = String::from_utf8_lossy(&caps_out.stdout);
    for op in [
        "inquisition.simulate",
        "maintenance.evaluate",
        "verify.lane.formal",
        "attest.verify_upstream",
    ] {
        assert!(caps_text.contains(op), "capabilities output missing {op}");
    }
}

#[test]
fn issue_2145_r0_only_succession_five_layers_negative_controls_and_conflicting_issuers() {
    let key_r0 = CustodySigningKey::from_seed("root-r0", &[17u8; 32]).unwrap();
    let key_r1 = CustodySigningKey::from_seed("successor-r1", &[18u8; 32]).unwrap();
    let key_r2 = CustodySigningKey::from_seed("successor-r2", &[19u8; 32]).unwrap();
    let t0 = 1_797_380_000u64;

    let input = build_attestation_input();
    let envelope = publish_federated_attestation(&input, &key_r0).unwrap();
    let genesis_seal = create_archival_custody_seal(
        "seal-r0-only-2145",
        envelope,
        DEFAULT_RETENTION_HORIZON_YEARS,
        t0,
    )
    .unwrap();
    let suite_r1 = HybridCustodySuite {
        classical_alg: ClassicalSignatureAlg::Ed25519,
        pq_signature_alg: PostQuantumSignatureAlg::MlDsa87,
        pq_archival_backup_alg: Some(PostQuantumSignatureAlg::SlhDsaShake256f),
        pq_kem_alg: Some(PostQuantumKemAlg::MlKem1024),
        fips_references: vec![
            "FIPS-203".to_string(),
            "FIPS-204".to_string(),
            "FIPS-205".to_string(),
        ],
    };

    // Trust policy pins ONLY R0 (neither R1 nor R2 is preloaded).
    let mut trusted_r0_only = BTreeMap::new();
    trusted_r0_only.insert("root-r0".to_string(), key_r0.public_key_hex());
    let mut key_scopes = BTreeMap::new();
    key_scopes.insert(
        "root-r0".to_string(),
        vec![
            "repo:decapodlabs/decapod:src/app.rs".to_string(),
            "repo:decapodlabs/decapod:src/lib.rs".to_string(),
        ],
    );
    let r0_policy = OfflineTrustPolicy {
        trusted_ed25519_keys: trusted_r0_only.clone(),
        expected_repo_id: Some("repo:decapodlabs/decapod".to_string()),
        expected_commit_sha: Some("f".repeat(64)),
        require_fips205_archival_backup: true,
        accepted_amendment_rules: vec!["amend-rule-r0-v1".to_string()],
        key_scopes: key_scopes.clone(),
        required_scope: Some("repo:decapodlabs/decapod:src/app.rs".to_string()),
        ..OfflineTrustPolicy::default()
    };

    // 1. Negative baseline: without an R0-signed succession cert, R1 is NOT trusted.
    let mut uncert_seal = genesis_seal.clone();
    append_archival_renewal(
        &mut uncert_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
    )
    .unwrap();
    let v_uncert = verify_archival_seal_offline(&uncert_seal, &r0_policy);
    assert!(!v_uncert.valid);
    assert_eq!(
        v_uncert.layers.seal_integrity,
        VerificationLayerState::Passed
    );
    assert_eq!(
        v_uncert.layers.issuer_eligibility,
        VerificationLayerState::Failed
    );
    assert_eq!(
        v_uncert.layers.observed_enforcement,
        ObservedEnforcementLayerState::NotProvidedByArchiveSeal
    );
    assert!(
        v_uncert
            .violations
            .iter()
            .any(|v| v.contains("ATTESTATION_UNTRUSTED_ISSUER_KEY"))
    );

    // 2. Positive R0-only 2-link succession chain (R0 -> R1 -> R2) with ONLY R0 trusted,
    //    preserving dissent, challenge, and forward-only authorized correction with effective times!
    let mut chained_seal = genesis_seal.clone();
    let cert_r0_to_r1 = issue_authority_succession_certificate(
        "succ-r0-r1",
        &key_r0,
        &key_r1,
        "amend-rule-r0-v1",
        t0 + 100,
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        true,
    )
    .unwrap();
    let dissent_rec = sign_archival_governance_record(
        "gov-dissent-1",
        GovernanceRecordKind::Dissent,
        &key_r0,
        chained_seal.genesis_seal_digest.clone(),
        "repo:decapodlabs/decapod:src/app.rs",
        t0 + 200,
        "Minority reviewer noted timing constraint on rotation",
        false,
    )
    .unwrap();
    let challenge_rec = sign_archival_governance_record(
        "gov-challenge-1",
        GovernanceRecordKind::Challenge,
        &key_r1,
        chained_seal.genesis_seal_digest.clone(),
        "repo:decapodlabs/decapod:src/app.rs",
        t0 + 300,
        "Challenge requesting explicit FIPS-205 verification on link 1",
        false,
    )
    .unwrap();
    let correction_rec = sign_archival_governance_record(
        "gov-correction-1",
        GovernanceRecordKind::AuthorizedCorrection,
        &key_r1,
        chained_seal.genesis_seal_digest.clone(),
        "repo:decapodlabs/decapod:src/app.rs",
        t0 + 400,
        "Forward-only correction appending clarifying metadata without rewriting R0",
        false,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut chained_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
        Some(cert_r0_to_r1),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        vec![dissent_rec, challenge_rec, correction_rec],
    )
    .unwrap();

    // Link 2: R1 delegates narrow scope to R2 under the same previously accepted rule.
    let cert_r1_to_r2 = issue_authority_succession_certificate(
        "succ-r1-r2",
        &key_r1,
        &key_r2,
        "amend-rule-r0-v1",
        t0 + SECONDS_PER_YEAR + 100,
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        false,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut chained_seal,
        t0 + 2 * SECONDS_PER_YEAR,
        ArchivalRenewalReason::AlgorithmMigration,
        suite_r1.clone(),
        &key_r2,
        "pq-r2",
        format!("sha256:{}", "7".repeat(64)),
        Some(cert_r1_to_r2),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        Vec::new(),
    )
    .unwrap();

    let v_ok = verify_archival_seal_offline(&chained_seal, &r0_policy);
    assert!(
        v_ok.valid,
        "R0-only succession failed: {:?}",
        v_ok.violations
    );
    assert_eq!(v_ok.layers.seal_integrity, VerificationLayerState::Passed);
    assert_eq!(
        v_ok.layers.issuer_eligibility,
        VerificationLayerState::Passed
    );
    assert_eq!(
        v_ok.layers.scoped_delegation,
        VerificationLayerState::Passed
    );
    assert_eq!(
        v_ok.layers.policy_adjudication,
        VerificationLayerState::Passed
    );
    assert_eq!(
        v_ok.layers.observed_enforcement,
        ObservedEnforcementLayerState::NotProvidedByArchiveSeal
    );
    assert_eq!(
        v_ok.admitted_keys,
        vec![
            "root-r0".to_string(),
            "successor-r1".to_string(),
            "successor-r2".to_string()
        ]
    );
    assert_eq!(v_ok.preserved_governance_records.len(), 3);
    assert!(
        !v_ok
            .residual_trust_assumptions
            .quorum_signatures_audit_prevent_capture
    );
    assert!(
        !v_ok
            .residual_trust_assumptions
            .universal_operator_root_installed
    );

    // 3. Negative control: authentic signer R1 exercising scope outside its narrowed grant.
    let mut out_of_scope_seal = genesis_seal.clone();
    let cert_narrow = issue_authority_succession_certificate(
        "succ-narrow",
        &key_r0,
        &key_r1,
        "amend-rule-r0-v1",
        t0 + 100,
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        true,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut out_of_scope_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
        Some(cert_narrow.clone()),
        vec!["repo:decapodlabs/decapod:src/lib.rs".to_string()],
        Vec::new(),
    )
    .unwrap();
    let v_oos = verify_archival_seal_offline(&out_of_scope_seal, &r0_policy);
    assert!(!v_oos.valid);
    assert_eq!(v_oos.layers.seal_integrity, VerificationLayerState::Passed);
    assert_eq!(
        v_oos.layers.issuer_eligibility,
        VerificationLayerState::Passed
    );
    assert_eq!(
        v_oos.layers.scoped_delegation,
        VerificationLayerState::Failed
    );
    assert!(
        v_oos
            .violations
            .iter()
            .any(|v| v.contains("ARCHIVAL_SIGNER_OUTSIDE_SCOPE"))
    );

    // 4. Negative control: delegate R1 attempting to broaden its own grant when delegating to R2.
    let mut broaden_seal = genesis_seal.clone();
    append_archival_renewal_with_governance(
        &mut broaden_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
        Some(cert_narrow),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        Vec::new(),
    )
    .unwrap();
    let cert_broaden = issue_authority_succession_certificate(
        "succ-broaden",
        &key_r1,
        &key_r2,
        "amend-rule-r0-v1",
        t0 + SECONDS_PER_YEAR + 100,
        vec![
            "repo:decapodlabs/decapod:src/app.rs".to_string(),
            "repo:decapodlabs/decapod:src/lib.rs".to_string(),
        ],
        false,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut broaden_seal,
        t0 + 2 * SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r2,
        "pq-r2",
        format!("sha256:{}", "7".repeat(64)),
        Some(cert_broaden),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        Vec::new(),
    )
    .unwrap();
    let v_broaden = verify_archival_seal_offline(&broaden_seal, &r0_policy);
    assert!(!v_broaden.valid);
    assert_eq!(
        v_broaden.layers.scoped_delegation,
        VerificationLayerState::Failed
    );
    assert!(
        v_broaden
            .violations
            .iter()
            .any(|v| v.contains("ARCHIVAL_DELEGATION_SCOPE_BROADENING"))
    );

    // 5. Negative control: proposed amendment attempting to authorize itself.
    let mut self_auth_seal = genesis_seal.clone();
    let mut self_cert = issue_authority_succession_certificate(
        "succ-self-amend",
        &key_r0,
        &key_r1,
        "amend-rule-proposed-v2",
        t0 + 100,
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        false,
    )
    .unwrap();
    self_cert.proposed_amendment_rule_override = Some("amend-rule-proposed-v2".to_string());
    append_archival_renewal_with_governance(
        &mut self_auth_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1.clone(),
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
        Some(self_cert),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        Vec::new(),
    )
    .unwrap();
    let v_self = verify_archival_seal_offline(&self_auth_seal, &r0_policy);
    assert!(!v_self.valid);
    assert!(
        v_self
            .violations
            .iter()
            .any(|v| v.contains("ARCHIVAL_SELF_AUTHORIZING_AMENDMENT"))
    );

    // 6. Negative control: R1 attempting to rewrite R0 history via governance record.
    let mut rewrite_seal = genesis_seal.clone();
    let cert_for_rewrite = issue_authority_succession_certificate(
        "succ-rewrite",
        &key_r0,
        &key_r1,
        "amend-rule-r0-v1",
        t0 + 100,
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        false,
    )
    .unwrap();
    let rewrite_rec = sign_archival_governance_record(
        "gov-rewrite-r0",
        GovernanceRecordKind::AuthorizedCorrection,
        &key_r1,
        rewrite_seal.genesis_seal_digest.clone(),
        "repo:decapodlabs/decapod:src/app.rs",
        t0 - 10,
        "Attempt to retroactively rewrite R0 genesis history",
        true,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut rewrite_seal,
        t0 + SECONDS_PER_YEAR,
        ArchivalRenewalReason::KeyRotation,
        suite_r1,
        &key_r1,
        "pq-r1",
        format!("sha256:{}", "6".repeat(64)),
        Some(cert_for_rewrite),
        vec!["repo:decapodlabs/decapod:src/app.rs".to_string()],
        vec![rewrite_rec],
    )
    .unwrap();
    let v_rewrite = verify_archival_seal_offline(&rewrite_seal, &r0_policy);
    assert!(!v_rewrite.valid);
    assert!(!v_rewrite.genesis_payload_preserved);
    assert!(
        v_rewrite
            .violations
            .iter()
            .any(|v| v.contains("ARCHIVAL_HISTORY_REWRITE_REJECTED"))
    );

    // 7. Order-independent conflicting-issuer adjudication ([A, B] == [B, A]).
    let issuer_a = CustodySigningKey::from_seed("issuer-a", &[41u8; 32]).unwrap();
    let issuer_b = CustodySigningKey::from_seed("issuer-b", &[42u8; 32]).unwrap();
    let stmt_a = sign_issuer_policy_statement(
        "stmt-a",
        &issuer_a,
        "authority-source-a",
        "scope:release-gate",
        "rule-deploy",
        format!("sha256:{}", "a".repeat(64)),
        "allow",
        t0 + 500,
    )
    .unwrap();
    let stmt_b = sign_issuer_policy_statement(
        "stmt-b",
        &issuer_b,
        "authority-source-b",
        "scope:release-gate",
        "rule-deploy",
        format!("sha256:{}", "b".repeat(64)),
        "deny",
        t0 + 500,
    )
    .unwrap();

    let mut trusted_conflict = BTreeMap::new();
    trusted_conflict.insert("issuer-a".to_string(), issuer_a.public_key_hex());
    trusted_conflict.insert("issuer-b".to_string(), issuer_b.public_key_hex());
    let unrelated = vec!["scope:local-docs-edit".to_string()];

    // 7a. Without precedence -> unresolved scoped conflict; unrelated local work remains available.
    let policy_no_prec = OfflineTrustPolicy {
        trusted_ed25519_keys: trusted_conflict.clone(),
        ..OfflineTrustPolicy::default()
    };
    let v_ab = adjudicate_conflicting_issuers(
        &[stmt_a.clone(), stmt_b.clone()],
        &policy_no_prec,
        &unrelated,
    );
    let v_ba = adjudicate_conflicting_issuers(
        &[stmt_b.clone(), stmt_a.clone()],
        &policy_no_prec,
        &unrelated,
    );
    assert_eq!(
        v_ab, v_ba,
        "conflicting-issuer adjudication must be strictly order-independent"
    );
    assert_eq!(
        v_ab.scope_results[0].status,
        ScopeConflictStatus::UnresolvedScopedConflict
    );
    assert_eq!(v_ab.blocked_scopes, vec!["scope:release-gate".to_string()]);
    assert!(v_ab.unrelated_local_work_available);
    assert_eq!(
        v_ab.available_unrelated_scopes,
        vec!["scope:local-docs-edit".to_string()]
    );

    // 7b. With pre-existing precedence [issuer-b, issuer-a] -> deterministic precedence wins in both orders.
    let policy_with_prec = OfflineTrustPolicy {
        trusted_ed25519_keys: trusted_conflict,
        issuer_precedence: vec!["issuer-b".to_string(), "issuer-a".to_string()],
        ..OfflineTrustPolicy::default()
    };
    let p_ab = adjudicate_conflicting_issuers(
        &[stmt_a.clone(), stmt_b.clone()],
        &policy_with_prec,
        &unrelated,
    );
    let p_ba = adjudicate_conflicting_issuers(&[stmt_b, stmt_a], &policy_with_prec, &unrelated);
    assert_eq!(p_ab, p_ba);
    assert_eq!(
        p_ab.scope_results[0].status,
        ScopeConflictStatus::ResolvedByAcceptedPrecedence
    );
    assert_eq!(
        p_ab.scope_results[0].winning_issuer_key_id.as_deref(),
        Some("issuer-b")
    );
    assert_eq!(
        p_ab.scope_results[0].winning_decision.as_deref(),
        Some("deny")
    );
    assert_eq!(
        p_ab.scope_results[0].dissenting_statement_ids,
        vec!["stmt-a"]
    );
    assert!(p_ab.blocked_scopes.is_empty());
}
