//! Integration and negative-control tests for Cloud routing 1:1 parity & Supabase conformance (#1369).

use decapod::core::cloud_routing_conformance::{
    CLOUD_ROUTING_CONFORMANCE_SCHEMA_VERSION, CloudOperationParityStatus,
    CloudRoutingConformanceVerdict, CloudRoutingScenarioKind, CloudRoutingScenarioObservation,
    ExecutionEnvironmentClass, LogicalDatastoreOperation, canonical_cloud_operation_parity_matrix,
    evaluate_cloud_routing_conformance, required_cloud_routing_scenarios,
};

fn complete_observations_for(
    env: ExecutionEnvironmentClass,
) -> Vec<CloudRoutingScenarioObservation> {
    required_cloud_routing_scenarios()
        .iter()
        .map(|&scenario| CloudRoutingScenarioObservation {
            scenario,
            environment: env,
            passed: true,
            independent_state_readback: true,
            local_sqlite_touched: false,
            secret_or_credential_leaked: false,
            historical_proof_retained_and_drift_invalidated: if scenario
                == CloudRoutingScenarioKind::CommitBoundProofDiscoveryAndStaleness
            {
                Some(true)
            } else {
                None
            },
            detail: format!("verified {scenario:?} in {env:?}"),
        })
        .collect()
}

#[test]
fn canonical_cloud_parity_matrix_forbids_sqlite_fallback_and_declares_unsupported_ops() {
    let matrix = canonical_cloud_operation_parity_matrix();
    assert_eq!(matrix.len(), 10);

    // Zero operations on Cloud may permit silent local SQLite fallback.
    assert!(matrix.iter().all(|e| !e.permits_local_sqlite_fallback));

    // Direct SQLite file access must be explicitly marked unsupported with a typed refusal code.
    let direct = matrix
        .iter()
        .find(|e| e.operation == LogicalDatastoreOperation::DirectSqliteFileAccess)
        .expect("DirectSqliteFileAccess must be in parity matrix");
    assert_eq!(
        direct.cloud_status,
        CloudOperationParityStatus::ExplicitlyUnsupported
    );
    assert_eq!(
        direct.cloud_unsupported_code,
        Some("CLOUD_DIRECT_SQLITE_FORBIDDEN")
    );

    // One-winner claim, lease renew, completion, commit proof, and custody bind require fencing/CAS.
    for fenced_op in [
        LogicalDatastoreOperation::TodoClaimFenced,
        LogicalDatastoreOperation::TodoRenewLease,
        LogicalDatastoreOperation::TodoComplete,
        LogicalDatastoreOperation::CommitProofAttest,
        LogicalDatastoreOperation::WorkspaceCustodyBind,
    ] {
        let entry = matrix
            .iter()
            .find(|e| e.operation == fenced_op)
            .expect("fenced operation present");
        assert_eq!(
            entry.cloud_status,
            CloudOperationParityStatus::SupportedParity
        );
        assert!(entry.requires_fencing_or_cas);
    }
}

#[test]
fn cloud_routing_conformance_separates_fixture_local_postgres_and_hosted_supabase() {
    // Isolated local fixture alone passes only its scoped environment—never hosted Supabase!
    let fixture_only = complete_observations_for(ExecutionEnvironmentClass::IsolatedLocalFixture);
    let scoped = evaluate_cloud_routing_conformance(&fixture_only);
    assert_eq!(
        scoped.schema_version,
        CLOUD_ROUTING_CONFORMANCE_SCHEMA_VERSION
    );
    assert_eq!(
        scoped.verdict,
        CloudRoutingConformanceVerdict::PassedScopedEnvironmentOnly
    );
    assert!(scoped.isolated_fixture_passed);
    assert!(!scoped.real_local_postgres_passed);
    assert!(!scoped.actual_hosted_supabase_passed);
    assert!(scoped.zero_local_sqlite_fallback_verified);
    assert!(scoped.blockers.is_empty());

    // Only when all three distinct tiers execute all 12 scenarios cleanly is AllEnvironments passed.
    let mut all_three = fixture_only;
    all_three.extend(complete_observations_for(
        ExecutionEnvironmentClass::RealLocalPostgres,
    ));
    all_three.extend(complete_observations_for(
        ExecutionEnvironmentClass::ActualHostedSupabase,
    ));
    let full = evaluate_cloud_routing_conformance(&all_three);
    assert_eq!(
        full.verdict,
        CloudRoutingConformanceVerdict::PassedAllEnvironments
    );
    assert!(full.isolated_fixture_passed);
    assert!(full.real_local_postgres_passed);
    assert!(full.actual_hosted_supabase_passed);
    assert!(full.missing_scenarios.is_empty());
    assert!(full.blockers.is_empty());
}

#[test]
fn cloud_routing_conformance_rejects_sqlite_fallback_secret_leak_and_missing_readback() {
    // 1. Shadow local SQLite touch on DeniedUnpaidRepo fails closed.
    let mut sqlite_leak =
        complete_observations_for(ExecutionEnvironmentClass::IsolatedLocalFixture);
    sqlite_leak
        .iter_mut()
        .find(|o| o.scenario == CloudRoutingScenarioKind::DeniedUnpaidRepo)
        .unwrap()
        .local_sqlite_touched = true;
    let r1 = evaluate_cloud_routing_conformance(&sqlite_leak);
    assert_eq!(r1.verdict, CloudRoutingConformanceVerdict::FailedInvariant);
    assert!(!r1.zero_local_sqlite_fallback_verified);
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "CLOUD_SHADOW_LOCAL_SQLITE_TOUCHED:DeniedUnpaidRepo")
    );

    // 2. Credential/secret leakage fails closed.
    let mut secret_leak =
        complete_observations_for(ExecutionEnvironmentClass::ActualHostedSupabase);
    secret_leak
        .iter_mut()
        .find(|o| o.scenario == CloudRoutingScenarioKind::OpaqueIdentityAndSecretHygiene)
        .unwrap()
        .secret_or_credential_leaked = true;
    let r2 = evaluate_cloud_routing_conformance(&secret_leak);
    assert_eq!(r2.verdict, CloudRoutingConformanceVerdict::FailedInvariant);
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "CLOUD_CREDENTIAL_OR_SECRET_LEAKED:OpaqueIdentityAndSecretHygiene")
    );

    // 3. Commit-bound proof without drift invalidation fails closed.
    let mut stale_proof = complete_observations_for(ExecutionEnvironmentClass::RealLocalPostgres);
    stale_proof
        .iter_mut()
        .find(|o| o.scenario == CloudRoutingScenarioKind::CommitBoundProofDiscoveryAndStaleness)
        .unwrap()
        .historical_proof_retained_and_drift_invalidated = Some(false);
    let r3 = evaluate_cloud_routing_conformance(&stale_proof);
    assert_eq!(r3.verdict, CloudRoutingConformanceVerdict::FailedInvariant);
    assert!(
        r3.blockers
            .iter()
            .any(|b| b == "CLOUD_COMMIT_PROOF_DRIFT_INVALIDATION_UNPROVEN")
    );

    // 4. Incomplete matrix fails closed.
    let partial = &complete_observations_for(ExecutionEnvironmentClass::IsolatedLocalFixture)[..4];
    let r4 = evaluate_cloud_routing_conformance(partial);
    assert_eq!(r4.verdict, CloudRoutingConformanceVerdict::FailedInvariant);
    assert_eq!(r4.missing_scenarios.len(), 8);
}
