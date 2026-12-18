//! Integration and negative-control tests for Buildkite-vs-native validation parity (#779).

use decapod::core::buildkite_native_parity::{
    BUILDKITE_NATIVE_PARITY_SCHEMA_VERSION, ValidationParityObservation, ValidationParityVerdict,
    ValidationProviderSelection, evaluate_buildkite_native_parity, resolve_validation_provider,
};

fn base_observation(buildkite_enabled: Option<bool>) -> ValidationParityObservation {
    let provider = resolve_validation_provider(buildkite_enabled);
    let checks = vec![
        "lint_fmt".to_string(),
        "lint_clippy".to_string(),
        "tests_core".to_string(),
        "tests_cli".to_string(),
        "governance_checkpoints".to_string(),
    ];
    ValidationParityObservation {
        validation_buildkite_preflights: buildkite_enabled,
        provider_executed: provider,
        candidate_commit_sha: "b76cf9e1a5b476b5a71e1804c3b697b268ec7f42".to_string(),
        material_digest: "sha256:a93e80d55eb4d902ba08e2c4e57dba9d86cfbf9d41032cb80d7ed980f03779e1"
            .to_string(),
        accepted_target_sha_at_run: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
        current_accepted_target_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
        same_workbranch_used: true,
        required_suite_checks: checks.clone(),
        verified_custody_checks: checks,
        ci_only_selector_verified: true,
        release_or_deploy_path_reachable: false,
        green_label_only_without_custody: false,
        substituted_github_actions_for_buildkite: false,
        native_disabled_compile_or_test_proof: false,
    }
}

#[test]
fn default_off_selects_native_full_suite_and_explicit_true_selects_buildkite() {
    assert_eq!(
        resolve_validation_provider(None),
        ValidationProviderSelection::NativeFullSuite
    );
    assert_eq!(
        resolve_validation_provider(Some(false)),
        ValidationProviderSelection::NativeFullSuite
    );
    assert_eq!(
        resolve_validation_provider(Some(true)),
        ValidationProviderSelection::BuildkitePreflight
    );

    let native = evaluate_buildkite_native_parity(&base_observation(None));
    assert_eq!(
        native.schema_version,
        BUILDKITE_NATIVE_PARITY_SCHEMA_VERSION
    );
    assert_eq!(
        native.verdict,
        ValidationParityVerdict::NativeFullSuiteProven
    );
    assert!(native.merge_parity_current);
    assert!(native.blockers.is_empty());

    let bk = evaluate_buildkite_native_parity(&base_observation(Some(true)));
    assert_eq!(
        bk.verdict,
        ValidationParityVerdict::BuildkiteFullSuiteProven
    );
    assert!(bk.blockers.is_empty());
}

#[test]
fn buildkite_and_native_parity_reject_stale_target_release_path_and_provider_substitution() {
    // 1. Accepted target advance invalidates stale merge-parity proof.
    let mut stale = base_observation(Some(true));
    stale.current_accepted_target_sha = "1111111111111111111111111111111111111111".to_string();
    let r1 = evaluate_buildkite_native_parity(&stale);
    assert_eq!(r1.verdict, ValidationParityVerdict::ParityBlocked);
    assert!(!r1.merge_parity_current);
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "VALIDATION_STALE_ACCEPTED_TARGET_DRIFT")
    );

    // 2. Bare bk preflight / reachable release path / GitHub substitution fails closed.
    let mut bad_bk = base_observation(Some(true));
    bad_bk.ci_only_selector_verified = false;
    bad_bk.release_or_deploy_path_reachable = true;
    bad_bk.substituted_github_actions_for_buildkite = true;
    bad_bk.green_label_only_without_custody = true;
    let r2 = evaluate_buildkite_native_parity(&bad_bk);
    assert_eq!(r2.verdict, ValidationParityVerdict::ParityBlocked);
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "VALIDATION_CI_ONLY_SELECTOR_UNVERIFIED")
    );
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "VALIDATION_RELEASE_OR_DEPLOY_PATH_FORBIDDEN")
    );
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "BUILDKITE_PROFILE_CANNOT_ACCEPT_GITHUB_ACTIONS_SUBSTITUTE")
    );
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "VALIDATION_GREEN_LABEL_WITHOUT_CUSTODY_FORBIDDEN")
    );

    // 3. Native false toggle must never disable compile/test proof.
    let mut weakened_native = base_observation(Some(false));
    weakened_native.native_disabled_compile_or_test_proof = true;
    let r3 = evaluate_buildkite_native_parity(&weakened_native);
    assert_eq!(r3.verdict, ValidationParityVerdict::ParityBlocked);
    assert!(
        r3.blockers
            .iter()
            .any(|b| b == "NATIVE_PROFILE_CANNOT_DISABLE_FULL_SUITE_PROOF")
    );
}
