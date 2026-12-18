//! Integration and negative-control tests for container-custody proof verification (#1379).

use decapod::core::container_custody_proof::{
    CONTAINER_CUSTODY_PROOF_SCHEMA_VERSION, ContainerCustodyObservation, ContainerCustodyVerdict,
    ContainerExecutionIdentity, CustodyGateDisposition, CustodySuiteResult,
    evaluate_container_custody_proof, required_custody_regression_suites,
};

fn passing_suites() -> Vec<CustodySuiteResult> {
    required_custody_regression_suites()
        .iter()
        .map(|&suite| CustodySuiteResult {
            suite,
            disposition: CustodyGateDisposition::Passed,
            passed_count: 12,
            failed_count: 0,
            skipped_count: 0,
        })
        .collect()
}

fn genuine_container_observation() -> ContainerCustodyObservation {
    ContainerCustodyObservation {
        identity: ContainerExecutionIdentity {
            docker_available: true,
            in_container: true,
            container_id: Some("ctr-decapod-custody-20261218".to_string()),
            workspace_root: "/workspace/.decapod/workspaces/isolated-1379".to_string(),
            candidate_commit_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
            validator_version: "0.194.1".to_string(),
        },
        official_validation_passed_at_head: true,
        native_templates_and_fixtures_scanned: true,
        fixture_exemption_or_policy_weakening_present: false,
        suites: passing_suites(),
        skipped_or_unavailable_custody_gates: Vec::new(),
        unresolved_findings: Vec::new(),
    }
}

#[test]
fn genuine_container_custody_passes_when_identity_suites_and_scans_are_complete() {
    let report = evaluate_container_custody_proof(&genuine_container_observation());
    assert_eq!(
        report.schema_version,
        CONTAINER_CUSTODY_PROOF_SCHEMA_VERSION
    );
    assert_eq!(
        report.verdict,
        ContainerCustodyVerdict::ContainerCustodyProven
    );
    assert!(report.establishes_container_custody);
    assert!(report.missing_suites.is_empty());
    assert!(report.blockers.is_empty());
}

#[test]
fn ordinary_host_receipt_never_establishes_container_custody_while_preserving_host_scope() {
    let mut host_only = genuine_container_observation();
    host_only.identity.docker_available = false;
    host_only.identity.in_container = false;
    host_only.identity.container_id = None;

    let report = evaluate_container_custody_proof(&host_only);
    assert_eq!(
        report.verdict,
        ContainerCustodyVerdict::HostScopedOnlyNotContainerCustody
    );
    assert!(!report.establishes_container_custody);
    assert!(report.ordinary_host_results_preserved);
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b == "CONTAINER_CUSTODY_DOCKER_UNAVAILABLE")
    );
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b == "CONTAINER_CUSTODY_NOT_IN_CONTAINER")
    );
}

#[test]
fn skipped_gates_unresolved_findings_and_fixture_exemptions_fail_closed() {
    // 1. Skipped custody gates and unresolved findings stay distinct from pass and are retained.
    let mut skipped = genuine_container_observation();
    skipped
        .skipped_or_unavailable_custody_gates
        .push("docker_workspace_custody_gate".to_string());
    skipped
        .unresolved_findings
        .push("gatekeeper: unverified fixture hash".to_string());
    let r1 = evaluate_container_custody_proof(&skipped);
    assert_eq!(
        r1.verdict,
        ContainerCustodyVerdict::CustodyProofFailedOrIncomplete
    );
    assert!(!r1.establishes_container_custody);
    assert_eq!(
        r1.retained_unresolved_findings,
        vec!["gatekeeper: unverified fixture hash".to_string()]
    );
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "CUSTODY_GATE_SKIPPED_OR_UNAVAILABLE:docker_workspace_custody_gate")
    );

    // 2. Fixture exemption or weakened publication policy fails closed.
    let mut weakened = genuine_container_observation();
    weakened.fixture_exemption_or_policy_weakening_present = true;
    weakened.native_templates_and_fixtures_scanned = false;
    let r2 = evaluate_container_custody_proof(&weakened);
    assert_eq!(
        r2.verdict,
        ContainerCustodyVerdict::CustodyProofFailedOrIncomplete
    );
    assert!(!r2.establishes_container_custody);
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "FIXTURE_EXEMPTION_OR_POLICY_WEAKENING_FORBIDDEN")
    );
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "NATIVE_TEMPLATES_OR_SCANNER_FIXTURES_UNSCANNED")
    );
}
