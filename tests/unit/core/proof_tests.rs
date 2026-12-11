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
fn anneal_pilot_2381_controlled_seven_case_qualification_and_orthogonality() {
    use crate::core::anneal_pilot::{
        ANNEAL_PINNED_COMMIT, ANNEAL_PINNED_VERSION, ANNEAL_SUPPORTED_TARGET,
        AnnealAssuranceDisposition, AnnealExecutionOrigin, AnnealRunnerAttestation,
        build_qualification_assessment, build_synthetic_valid_receipt_and_context,
        discover_anneal_capability, evaluate_anneal_receipt_evidence,
        inventory_pure_scalar_predicates, pilot_capacity_conservation_spec,
        run_synthetic_qualification_corpus, sha256_hex,
    };

    // 1. Verify pinned upstream metadata and #1907 code-connected pilot spec.
    let spec = pilot_capacity_conservation_spec();
    spec.verify_accepted_digest()
        .expect("pinned accepted spec digest must verify");
    assert!(!spec.spec_review_established);
    assert_eq!(
        spec.rust_symbol_path,
        "decapod::core::formal_obligations::CapacityAccountingState::conservation_holds"
    );
    assert!(
        inventory_pure_scalar_predicates()
            .iter()
            .any(|e| e.selected_for_pilot && e.symbol_path == spec.rust_symbol_path)
    );

    // 2. Run the full 7-case synthetic qualification corpus and verify honesty flags.
    let report = run_synthetic_qualification_corpus();
    assert_eq!(report.upstream_metadata.pinned_commit, ANNEAL_PINNED_COMMIT);
    assert_eq!(
        report.upstream_metadata.pinned_version,
        ANNEAL_PINNED_VERSION
    );
    assert!(report.synthetic_fixtures_only);
    assert!(!report.live_lean_executed);
    assert!(report.pilot_conformance.all_passed);
    assert_eq!(report.cases.len(), 7);
    assert!(report.all_cases_passed, "{report:#?}");

    // 3. Verify orthogonality: even a CheckedTheoremConditional result NEVER grants
    //    decapod validate readiness or unconditional soundness, and ordinary proof
    //    config remains completely unaffected without Anneal configured.
    let (valid_json, valid_ctx) = build_synthetic_valid_receipt_and_context();
    let valid_bytes = serde_json::to_vec(&valid_json).expect("serialize");
    let valid_env = evaluate_anneal_receipt_evidence(&valid_bytes, &valid_ctx);
    assert_eq!(
        valid_env.disposition,
        AnnealAssuranceDisposition::CheckedTheoremConditional
    );
    assert_eq!(
        valid_env.execution_origin,
        AnnealExecutionOrigin::SyntheticQualificationFixture
    );
    assert!(!valid_env.tcb_audit_completed);
    assert!(!valid_env.review_surface_complete);
    assert!(!valid_env.grants_validation_readiness);
    assert!(!valid_env.unconditional_soundness_claimed);
    assert!(valid_env.advisory_only);

    // 4. Verify scope elevation (`require_crate_scope`) distinguishes UnitTheorem vs CrateTheorem.
    let mut crate_req_ctx = valid_ctx.clone();
    crate_req_ctx.require_crate_scope = true;
    let scoped_env = evaluate_anneal_receipt_evidence(&valid_bytes, &crate_req_ctx);
    assert_eq!(
        scoped_env.disposition,
        AnnealAssuranceDisposition::ScopedOrIncomplete
    );
    assert!(
        scoped_env
            .rejection_codes
            .iter()
            .any(|c| c == "SELECTED_UNIT_SCOPE_ONLY")
    );

    // 5. Verify tampered accepted_spec_digest fails closed as WeakenedOrVacuousSpec.
    let mut tampered_spec_ctx = valid_ctx.clone();
    tampered_spec_ctx
        .expected_property
        .postconditions
        .push("ensures(true)".to_string());
    let tampered_env = evaluate_anneal_receipt_evidence(&valid_bytes, &tampered_spec_ctx);
    assert_eq!(
        tampered_env.disposition,
        AnnealAssuranceDisposition::WeakenedOrVacuousSpec
    );

    // 6. Verify specification_manifest_sha256 drift invalidates as StaleOrInapplicable.
    let mut spec_drift_json = valid_json.clone();
    let drifted_sha = sha256_hex(b"drifted-spec-manifest");
    spec_drift_json["specification_manifest_sha256"] = serde_json::json!(drifted_sha);
    spec_drift_json["audit"]["bindings"]["specificationManifestSha256"] =
        serde_json::json!(drifted_sha);
    let drifted_bytes = serde_json::to_vec(&spec_drift_json).expect("serialize");
    let mut drifted_ctx = valid_ctx.clone();
    drifted_ctx.runner_attestation = Some(AnnealRunnerAttestation::signed_by_runner(
        &drifted_ctx.candidate_commit_sha,
        &drifted_ctx.expected_executable_sha256,
        &sha256_hex(&drifted_bytes),
        0,
    ));
    let drifted_env = evaluate_anneal_receipt_evidence(&drifted_bytes, &drifted_ctx);
    assert_eq!(
        drifted_env.disposition,
        AnnealAssuranceDisposition::StaleOrInapplicable
    );
    assert!(
        drifted_env
            .rejection_codes
            .iter()
            .any(|c| c == "SPECIFICATION_MANIFEST_DRIFT")
    );

    // 7. Verify macOS arm64 host fails closed honestly without fabricating receipts,
    //    and assessment keeps the pilot advisory/experimental.
    let macos_cap = discover_anneal_capability(None, "aarch64-apple-darwin");
    assert!(!macos_cap.available);
    assert!(!macos_cap.host_supported);
    let linux_unconfigured = discover_anneal_capability(None, ANNEAL_SUPPORTED_TARGET);
    assert!(!linux_unconfigured.available);
    assert!(linux_unconfigured.host_supported);

    let assessment = build_qualification_assessment();
    assert_eq!(assessment.recommendation, "advisory_experimental_only");
    assert!(!assessment.promote_beyond_experimental);
    assert!(!assessment.live_linux_x86_64_execution_completed);
}
