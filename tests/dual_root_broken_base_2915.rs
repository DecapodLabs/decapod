//! Regression tests for DecapodLabs/decapod#2915: a dual-root Pass 1 failure is
//! classified by re-running the accepted verifier against the unmodified
//! accepted base. Classification improves diagnosis only; every outcome stays a
//! fail-closed publication blocker.

use decapod::core::validation_runtime::{
    AcceptedBaseParity, DualRootPass1Failure, classify_dual_root_pass1_failure,
    format_dual_root_pass1_failure,
};
use std::collections::BTreeSet;

fn overlaid() -> BTreeSet<String> {
    ["tests/fixture_clock_test.rs".to_string()]
        .into_iter()
        .collect()
}

#[test]
fn candidate_breaking_a_passing_base_verifier_stays_accepted_base_verifier_failed() {
    let class = classify_dual_root_pass1_failure(AcceptedBaseParity::BasePassed);
    assert_eq!(class, DualRootPass1Failure::CandidateRegression);
    assert_eq!(class.code(), "ACCEPTED_BASE_VERIFIER_FAILED");
    let msg = format_dual_root_pass1_failure(
        class,
        "unit",
        "abc123",
        Some(1),
        "Exited",
        &overlaid(),
        false,
        "",
    );
    assert!(msg.starts_with("ACCEPTED_BASE_VERIFIER_FAILED: accepted base verifier 'unit'"));
    assert!(msg.contains("accepted_base_parity=passed"));
    assert!(!msg.contains("BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE"));
}

#[test]
fn base_failing_identically_is_classified_broken_on_accepted_base_and_stays_blocked() {
    let class = classify_dual_root_pass1_failure(AcceptedBaseParity::BaseFailed);
    assert_eq!(class, DualRootPass1Failure::BrokenOnAcceptedBase);
    assert_eq!(class.code(), "BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE");
    let msg = format_dual_root_pass1_failure(
        class,
        "unit",
        "abc123",
        Some(1),
        "Exited",
        &overlaid(),
        false,
        "",
    );
    // Keeps the legacy prefix so existing repair routing and blockers still apply.
    assert!(
        msg.starts_with("ACCEPTED_BASE_VERIFIER_FAILED: BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE:")
    );
    assert!(msg.contains("unmodified accepted base abc123"));
    assert!(msg.contains("tests/fixture_clock_test.rs"));
    assert!(msg.contains("The gate remains closed"));
}

#[test]
fn inconclusive_parity_never_upgrades_confidence() {
    let class = classify_dual_root_pass1_failure(AcceptedBaseParity::Inconclusive);
    assert_eq!(class, DualRootPass1Failure::ParityInconclusive);
    assert_eq!(class.code(), "ACCEPTED_BASE_VERIFIER_FAILED");
    let msg = format_dual_root_pass1_failure(
        class,
        "unit",
        "abc123",
        None,
        "TimedOut",
        &overlaid(),
        true,
        ", rejected_contract_transitions=[]",
    );
    assert!(msg.contains("accepted_base_parity=inconclusive"));
    assert!(msg.contains("overlay_package_json_scripts=true"));
    assert!(msg.contains("rejected_contract_transitions=[]"));
    assert!(!msg.contains("BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE"));
}
