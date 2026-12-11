// Moved from src/decapod/core/proof.rs
use super::*;
use std::fs;
use tempfile::tempdir;

const SAMPLE_CONFIG: &str = r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
[[proof.commands]]
name = "lint"
command = "cargo"
args = ["test", "--lib"]
required = true
description = "unit tests"
"#;

fn write_project_with_config(tmp: &tempfile::TempDir, config_body: &str) {
    let decapod_dir = tmp.path().join(".decapod");
    fs::create_dir_all(decapod_dir.join("data")).expect("create decapod data dir");
    fs::write(decapod_dir.join("config.toml"), config_body).expect("write config");
}

#[test]
fn project_config_proof_commands_load_from_project_root() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    let config = load_proof_config(tmp.path()).expect("load proof config");
    assert_eq!(config.proof.len(), 1);
    assert_eq!(config.proof[0].name, "lint");
    assert_eq!(config.proof[0].args, vec!["test", "--lib"]);
}

#[test]
fn store_root_resolves_config_toml_proof_commands() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    let store_root = tmp.path().join(".decapod").join("data");

    let resolved = resolve_proof_config(&store_root).expect("resolve from store root");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "lint");
    assert_eq!(resolved.config.proof[0].command, "cargo");
}

#[test]
fn project_root_and_store_root_agree_on_command_set() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    let store_root = tmp.path().join(".decapod").join("data");

    let from_project = resolve_proof_config(tmp.path()).expect("project root");
    let from_store = resolve_proof_config(&store_root).expect("store root");
    assert_eq!(from_project.authority, from_store.authority);
    assert_eq!(
        from_project.config.proof.len(),
        from_store.config.proof.len()
    );
    assert_eq!(
        from_project.config.proof[0].name,
        from_store.config.proof[0].name
    );
}

#[test]
fn dual_live_registries_fail_closed() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);
    fs::write(
        tmp.path().join(".decapod").join("proofs.toml"),
        r#"
[[proof]]
name = "other"
command = "true"
required = true
"#,
    )
    .expect("write legacy registry");

    let err = resolve_proof_config(tmp.path()).expect_err("dual authority must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("PROOF_DUAL_AUTHORITY"),
        "expected dual authority error, got: {msg}"
    );
    assert!(msg.contains(PROOF_CONFIG_AUTHORITY));
    assert!(msg.contains(LEGACY_PROOF_REGISTRY));

    // Same failure via store-root path used by CLI.
    let store_root = tmp.path().join(".decapod").join("data");
    let err = resolve_proof_config(&store_root).expect_err("dual via store root");
    assert!(err.to_string().contains("PROOF_DUAL_AUTHORITY"));
}

#[test]
fn config_sourced_authority_is_config_toml() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    let resolved = resolve_proof_config(tmp.path()).expect("resolve");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
}

#[test]
fn legacy_only_registry_is_transitional_with_correct_provenance() {
    let tmp = tempdir().expect("tempdir");
    let decapod_dir = tmp.path().join(".decapod");
    fs::create_dir_all(decapod_dir.join("data")).expect("create dirs");
    fs::write(
        decapod_dir.join("config.toml"),
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
commands = []
"#,
    )
    .expect("write empty proof config");
    fs::write(
        decapod_dir.join("proofs.toml"),
        r#"
[[proof]]
name = "legacy-check"
command = "true"
required = true
description = "legacy only"
"#,
    )
    .expect("write legacy");

    let resolved = resolve_proof_config(tmp.path()).expect("legacy only");
    assert_eq!(resolved.authority, LEGACY_PROOF_REGISTRY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "legacy-check");
}

#[test]
fn empty_config_yields_empty_command_set_with_config_authority() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(
        &tmp,
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
commands = []
"#,
    );

    let resolved = resolve_proof_config(tmp.path()).expect("empty");
    assert!(resolved.config.proof.is_empty());
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
}

#[test]
fn schema_advertises_config_toml_as_live_authority() {
    let schema = schema();
    assert_eq!(
        schema.get("config_file").and_then(|v| v.as_str()),
        Some(PROOF_CONFIG_AUTHORITY)
    );
    assert_eq!(
        schema.get("authority_policy").and_then(|v| v.as_str()),
        Some("single_source_fail_closed")
    );
}

#[test]
fn malformed_config_proof_entry_fails() {
    let tmp = tempdir().expect("tempdir");
    write_project_with_config(
        &tmp,
        r#"schema_version = "1.0.0"

[init]
diagram_style = "ascii"
entrypoints = []

[repo]

[proof]
[[proof.commands]]
name = ""
command = "cargo"
required = true
"#,
    );

    let err = resolve_proof_config(tmp.path()).expect_err("malformed");
    let msg = err.to_string();
    assert!(msg.contains("non-empty"), "got: {msg}");
}

#[test]
fn resolve_project_root_rejects_unrelated_path() {
    let tmp = tempdir().expect("tempdir");
    // No .decapod under this path.
    let err = resolve_project_root(tmp.path()).expect_err("unrelated");
    let msg = err.to_string();
    assert!(msg.contains("PROOF_PROJECT_ROOT_UNRESOLVED"), "got: {msg}");
}

#[test]
fn buildkite_preflights_defaults_to_native_required_proof() {
    let proof: ProjectProofConfig = toml::from_str("").expect("legacy proof section");
    assert!(!proof.validation_buildkite_preflights);
    assert!(!ProjectProofConfig::default().validation_buildkite_preflights);

    let project: crate::cli::DecapodProjectConfig =
        toml::from_str(SAMPLE_CONFIG).expect("legacy project config");
    assert!(!project.proof.validation_buildkite_preflights);
    assert!(project.proof.commands[0].required);
    let without_proof = SAMPLE_CONFIG.split("[proof]").next().unwrap();
    let project: crate::cli::DecapodProjectConfig =
        toml::from_str(without_proof).expect("project without proof section");
    assert!(!project.proof.validation_buildkite_preflights);
}

#[test]
fn buildkite_preflights_runtime_loading_preserves_required_commands() {
    for enabled in [false, true] {
        let tmp = tempdir().expect("tempdir");
        let body = SAMPLE_CONFIG.replace(
            "[proof]",
            &format!("[proof]\nvalidation_buildkite_preflights = {enabled}"),
        );
        write_project_with_config(&tmp, &body);
        let project = crate::cli::DecapodProjectConfig::load(tmp.path()).expect("runtime config");
        assert_eq!(project.proof.validation_buildkite_preflights, enabled);
        let resolved = resolve_proof_config(tmp.path()).expect("proof commands");
        assert_eq!(resolved.config.proof.len(), 1);
        assert!(resolved.config.proof[0].required);
        assert_eq!(resolved.config.proof[0].args, ["test", "--lib"]);
        let serialized = toml::to_string(&project).expect("serialize config");
        let roundtrip: crate::cli::DecapodProjectConfig =
            toml::from_str(&serialized).expect("reload config");
        assert_eq!(roundtrip.proof.validation_buildkite_preflights, enabled);
    }
}

#[test]
fn buildkite_preflights_is_valid_without_project_commands() {
    let proof: ProjectProofConfig =
        toml::from_str("validation_buildkite_preflights = true").expect("provider config");
    assert!(proof.validation_buildkite_preflights);
    assert!(proof.commands.is_empty());
}

#[test]
fn buildkite_preflights_rejects_non_boolean_config_values() {
    for value in ["\"false\"", "1", "[]"] {
        let config = format!("validation_buildkite_preflights = {value}");
        assert!(toml::from_str::<ProjectProofConfig>(&config).is_err());
    }
}

#[test]
fn proof_agent_schema_describes_both_required_proof_providers() {
    let schema = schema();
    let field = schema["config_schema"]["proof"]["validation_buildkite_preflights"]
        .as_str()
        .expect("agent schema provider field");
    assert!(field.contains("default: false"));
    assert!(field.contains("native Decapod full required proof"));
    assert!(field.contains("Buildkite temporary-snapshot full required proof"));
    assert!(field.contains("neither disables proof"));

    let gha_field = schema["config_schema"]["proof"]["validation_github_actions_preflights"]
        .as_str()
        .expect("agent schema github actions provider field");
    assert!(gha_field.contains("default: false"));
    assert!(gha_field.contains("GitHub Actions"));
    assert!(gha_field.contains("independently accepted"));
    assert!(gha_field.contains("mutually exclusive with Buildkite"));
}

#[test]
fn executing_empty_proof_plan_fails_before_storage_or_success_events() {
    let tmp = tempdir().unwrap();
    let config = format!(
        "{}[proof]\ncommands = []\n",
        SAMPLE_CONFIG.split("[proof]").next().unwrap()
    );
    write_project_with_config(&tmp, &config);
    let root = tmp.path().join(".decapod/data");
    let store = Store {
        kind: crate::core::store::StoreKind::Repo,
        root: root.clone(),
    };
    let error = run_proofs(&store, tmp.path(), "empty-proof-regression").unwrap_err();
    assert!(error.to_string().contains("PROOF_PLAN_EMPTY"), "{error}");
    assert_eq!(
        fs::read_dir(root).unwrap().count(),
        0,
        "no proof or health event may be manufactured"
    );
}

#[test]
fn verification_lane_capability_discovery_is_offline_and_preserves_unconfigured_repos() {
    use crate::core::deterministic_verification::{
        ANNEAL_PINNED_REVISION, TEAR_PINNED_REVISION, VerificationAssuranceClass,
        VerificationProviderId, discover_verification_providers,
    };

    let tmp = tempdir().expect("tempdir");
    write_project_with_config(&tmp, SAMPLE_CONFIG);

    // Offline discovery on an unconfigured repo performs zero network/install and
    // leaves ordinary proof resolution untouched.
    let report = discover_verification_providers(None, Some("macos-aarch64"));
    assert!(!report.lane_enabled);
    assert_eq!(report.ordinary_validate_impact, "none");
    assert!(!report.network_install_performed);
    assert!(!report.requires_new_database);
    assert!(!report.requires_background_daemon);
    assert!(!report.grants_validation_or_release_readiness);
    assert_eq!(report.providers.len(), 2);

    let anneal = report
        .providers
        .iter()
        .find(|p| p.provider_id == VerificationProviderId::Anneal)
        .expect("anneal descriptor");
    assert_eq!(anneal.pinned_revision, ANNEAL_PINNED_REVISION);
    assert_eq!(
        anneal.primary_positive_assurance_class,
        VerificationAssuranceClass::MachineCheckedTheorem
    );
    assert!(!anneal.available_for_execution);
    assert!(!anneal.platform_supported);

    let tear = report
        .providers
        .iter()
        .find(|p| p.provider_id == VerificationProviderId::Tear)
        .expect("tear descriptor");
    assert_eq!(tear.pinned_revision, TEAR_PINNED_REVISION);
    assert_eq!(
        tear.primary_positive_assurance_class,
        VerificationAssuranceClass::BoundedDeterministicExploration
    );
    assert!(!tear.available_for_execution);

    // Ordinary proof config resolution remains 100% unchanged.
    let resolved = resolve_proof_config(tmp.path()).expect("ordinary proof config unaffected");
    assert_eq!(resolved.authority, PROOF_CONFIG_AUTHORITY);
    assert_eq!(resolved.config.proof.len(), 1);
    assert_eq!(resolved.config.proof[0].name, "lint");
}

#[test]
fn verification_lane_enforces_strict_orthogonality_and_dependency_invalidation() {
    use crate::core::deterministic_verification::{
        AcceptedProofObligationRequirement, CurrentVerificationContext, DeterminismBoundary,
        ExplorationBudget, PinnedProviderBinary, ResourceCeiling, ReviewAuditStatus,
        VERIFICATION_LANE_SCHEMA, VerificationAssuranceClass, VerificationExecutionEnvironment,
        VerificationInputDigests, VerificationLaneConfig, VerificationObligation,
        VerificationProviderId, VerificationRunnerObservation, VerificationScopeKind,
        VerificationSubjectBinding, compute_verification_runner_attestation,
        consume_verification_evidence_for_obligation, evaluate_verification_applicability,
        evaluate_verification_run,
    };
    use std::collections::BTreeMap;

    let exe_sha = "sha256_pinned_tear_bin";
    let cfg = VerificationLaneConfig {
        enabled: true,
        providers: vec![PinnedProviderBinary {
            provider: VerificationProviderId::Tear,
            pinned_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
            checker_version: "tear-0.1.0".to_string(),
            executable_path: "/opt/verified/tear".to_string(),
            executable_sha256: exe_sha.to_string(),
            lockfile_sha256: Some("lock_sha256".to_string()),
            allowed_flags: vec!["--deterministic".to_string()],
            supported_platforms: vec!["linux-x86_64".to_string()],
            license_reviewed: true,
            supply_chain_reviewed: true,
            tcb_audit_status: ReviewAuditStatus::PendingIndependentReview,
            spec_review_status: ReviewAuditStatus::PendingIndependentReview,
        }],
        resource_ceiling: ResourceCeiling::default(),
        allow_network_install: false,
        allow_production_credentials: false,
    };

    let budget = ExplorationBudget {
        max_steps: 512,
        max_schedules: 64,
        max_depth: 16,
        seed_count: 16,
        observed_states_explored: 300,
        observed_transitions_covered: 40,
        observed_branches_covered: Some(22),
        minimum_required_steps: Some(512),
        minimum_required_schedules: Some(64),
    };
    let inputs = VerificationInputDigests {
        model_digest: "model_v1".to_string(),
        fixture_digest: Some("fixture_v1".to_string()),
        config_digest: "cfg_v1".to_string(),
        schedule_digest: Some("sched_v1".to_string()),
        additional_digests: BTreeMap::new(),
    };
    let obligation = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "ob_orthogonality_2380".to_string(),
        property_name: "lease_fencing_bounded_safety".to_string(),
        provider: VerificationProviderId::Tear,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
            tree_sha: "tree_v1".to_string(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "issue:2380".to_string(),
            specification_revision: "spec_v1".to_string(),
            property_digest: "prop_v1".to_string(),
            declared_scope: "src/decapod/core/todo.rs::claim_task_with_lease".to_string(),
            scope_kind: VerificationScopeKind::BoundedStateMachineExploration,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
        expected_checker_version: "tear-0.1.0".to_string(),
        expected_toolchain_digest: "tc_v1".to_string(),
        input_digests: inputs.clone(),
        determinism_boundary: DeterminismBoundary::default(),
        exploration_budget: Some(budget.clone()),
        assumptions: vec!["discrete_logical_clock".to_string()],
        limitations: vec![],
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    let att = compute_verification_runner_attestation(
        &obligation.obligation_id,
        VerificationProviderId::Tear,
        &obligation.expected_provider_revision,
        exe_sha,
        &obligation.expected_toolchain_digest,
        &obligation.subject.property_digest,
        &inputs,
        0,
        false,
        &[],
        "tear: 300 states explored, 0 counterexamples",
        "",
    );
    let obs = VerificationRunnerObservation {
        provider: VerificationProviderId::Tear,
        provider_revision: obligation.expected_provider_revision.clone(),
        checker_version: "tear-0.1.0".to_string(),
        observed_executable_sha256: exe_sha.to_string(),
        observed_toolchain_digest: "tc_v1".to_string(),
        observed_property_digest: "prop_v1".to_string(),
        observed_input_digests: inputs,
        execution_environment: VerificationExecutionEnvironment {
            platform: "linux-x86_64".to_string(),
            isolation_boundary: "rootless_oci_container".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest: "tc_v1".to_string(),
        },
        exit_code: 0,
        timed_out: false,
        resource_ceiling_exceeded: false,
        sandbox_unavailable: false,
        unsupported_reason: None,
        counterexample_found: false,
        counterexample_trace: vec![],
        counterexample_seed: None,
        stdout: "tear: 300 states explored, 0 counterexamples".to_string(),
        stderr: String::new(),
        runtime_ms: 85,
        memory_mib: 128,
        output_bytes: 512,
        observed_budget: Some(budget),
        produced_by_trusted_runner: true,
        runner_attestation_sha256: att,
        evidence_refs: vec!["artifact://tear/run-1".to_string()],
        vacuous_or_admitted_hole_detected: false,
    };

    let record = evaluate_verification_run(Some(&cfg), &obligation, Some(&obs), "200Z");
    assert_eq!(
        record.assurance_class,
        VerificationAssuranceClass::BoundedDeterministicExploration
    );
    assert!(!record.grants_validation_or_release_readiness);

    let current = CurrentVerificationContext {
        repository_id: "DecapodLabs/decapod".to_string(),
        commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
        tree_sha: "tree_v1".to_string(),
        property_digest: "prop_v1".to_string(),
        model_digest: "model_v1".to_string(),
        config_digest: "cfg_v1".to_string(),
        toolchain_digest: "tc_v1".to_string(),
        provider_revision: VerificationProviderId::Tear.pinned_revision().to_string(),
        custody_revoked: false,
    };

    // 1. Explicitly accepted obligation requiring BoundedDeterministicExploration succeeds
    //    WITHOUT granting validation or release readiness.
    let accepted_bounded = AcceptedProofObligationRequirement {
        obligation_id: "ob_orthogonality_2380".to_string(),
        explicitly_accepted: true,
        required_assurance_classes: vec![
            VerificationAssuranceClass::BoundedDeterministicExploration,
        ],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let ok = consume_verification_evidence_for_obligation(&record, &current, &accepted_bounded);
    assert!(ok.satisfied);
    assert!(!ok.grants_validation_or_release_readiness);
    assert!(!ok.validate_pass_implies_verification);
    assert!(ok.ordinary_validate_unchanged);

    // 2. Bounded exploration NEVER satisfies an obligation requiring MachineCheckedTheorem.
    let accepted_theorem = AcceptedProofObligationRequirement {
        obligation_id: "ob_orthogonality_2380".to_string(),
        explicitly_accepted: true,
        required_assurance_classes: vec![VerificationAssuranceClass::MachineCheckedTheorem],
        require_reviewed_tcb: false,
        require_reviewed_spec: false,
    };
    let mismatch =
        consume_verification_evidence_for_obligation(&record, &current, &accepted_theorem);
    assert!(!mismatch.satisfied);
    assert!(
        mismatch
            .rejection_reasons
            .iter()
            .any(|r| r.contains("ASSURANCE_CLASS_MISMATCH"))
    );

    // 3. Unaccepted obligation never auto-consumes verifier output.
    let mut unaccepted = accepted_bounded.clone();
    unaccepted.explicitly_accepted = false;
    let denied = consume_verification_evidence_for_obligation(&record, &current, &unaccepted);
    assert!(!denied.satisfied);

    // 4. Changing any dependency (tree, property, model, toolchain, provider, or custody)
    //    invalidates applicability to StaleOrInapplicable and preserves historical record.
    for (label, mutate) in [
        (
            "TREE_SHA_CHANGED",
            (|c: &mut CurrentVerificationContext| c.tree_sha = "tree_v2".to_string())
                as fn(&mut CurrentVerificationContext),
        ),
        (
            "PROPERTY_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.property_digest = "prop_v2".to_string(),
        ),
        (
            "MODEL_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.model_digest = "model_v2".to_string(),
        ),
        (
            "TOOLCHAIN_DIGEST_CHANGED",
            |c: &mut CurrentVerificationContext| c.toolchain_digest = "tc_v2".to_string(),
        ),
        (
            "PROVIDER_REVISION_CHANGED",
            |c: &mut CurrentVerificationContext| c.provider_revision = "deadbeef".to_string(),
        ),
        ("CUSTODY_REVOKED", |c: &mut CurrentVerificationContext| {
            c.custody_revoked = true
        }),
    ] {
        let mut drifted = current.clone();
        mutate(&mut drifted);
        let app = evaluate_verification_applicability(&record, &drifted);
        assert!(!app.applicable, "expected drift for {label}");
        assert_eq!(
            app.effective_class,
            VerificationAssuranceClass::StaleOrInapplicable
        );
        assert!(app.historical_record_preserved);
        assert!(app.invalidation_reasons.contains(&label.to_string()));

        let consumed =
            consume_verification_evidence_for_obligation(&record, &drifted, &accepted_bounded);
        assert!(!consumed.satisfied);
        assert!(consumed.retained_finding.is_some());
    }
}

#[test]
fn formal_obligation_1907_bridge_preserves_taxonomy_boundaries() {
    use crate::core::deterministic_verification::{
        VerificationAssuranceClass, bridge_formal_obligation_verdict,
    };
    use crate::core::formal_obligations::{
        FORMAL_OBLIGATION_SCHEMA, FORMAL_VERDICT_SCHEMA, FormalCheckerKind, FormalClaimScope,
        FormalObligationRecord, FormalVerificationResult, FormalVerificationStatus,
    };

    let rec = FormalObligationRecord {
        schema: FORMAL_OBLIGATION_SCHEMA.to_string(),
        obligation_id: "ob_1907".to_string(),
        property_name: "conservation".to_string(),
        scope: FormalClaimScope::ModelOnly,
        checker_kind: FormalCheckerKind::Lean,
        checker_version: "4.16".to_string(),
        checker_executable_sha256: "sha".to_string(),
        checker_flags: vec![],
        model_source_path: "model.lean".to_string(),
        model_source_sha256: "msha".to_string(),
        proof_source_path: "proof.lean".to_string(),
        proof_source_sha256: "psha".to_string(),
        declared_assumptions: vec![],
        declared_imports: vec![],
        repository_id: "DecapodLabs/decapod".to_string(),
        task_id: "t1".to_string(),
        source_commit: "8fd6a0de1".to_string(),
        policy_digest: "p".to_string(),
        linking_argument: None,
    };

    let verified = FormalVerificationResult {
        schema: FORMAL_VERDICT_SCHEMA.to_string(),
        obligation_id: "ob_1907".to_string(),
        status: FormalVerificationStatus::VerifiedModelOnly,
        accepted_for_declared_assumptions_only: true,
        blanket_production_correctness_claimed: false,
        rejection_codes: vec![],
        details: vec![],
        runtime_ms: 10,
        storage_bytes: 100,
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &verified),
        VerificationAssuranceClass::MachineCheckedTheorem
    );

    let stale = FormalVerificationResult {
        status: FormalVerificationStatus::Stale,
        ..verified.clone()
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &stale),
        VerificationAssuranceClass::StaleOrInapplicable
    );

    let fabricated = FormalVerificationResult {
        status: FormalVerificationStatus::Rejected,
        rejection_codes: vec!["FABRICATED_TRANSCRIPT".to_string()],
        ..verified
    };
    assert_eq!(
        bridge_formal_obligation_verdict(&rec, &fabricated),
        VerificationAssuranceClass::InfrastructureOrCheckerFailure
    );
}
