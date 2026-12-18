//! Integration and negative-control tests for protected hosted Supabase service & connection modes (#1378).

use decapod::core::supabase_connection_modes::{
    ConnectionModeSupport, EXPECTED_SUPABASE_LIFECYCLE_EVENTS, EXPECTED_SUPABASE_RECEIPT_VERSION,
    HostedConnectionModeObservation, HostedProofOutcome, ProtectedHostedFixtureSpec,
    REQUIRED_SUPABASE_DENIAL_CASES, SUPABASE_CONNECTION_MODES_SCHEMA_VERSION,
    SupabaseConnectionMode, canonical_supabase_connection_mode_matrix,
    evaluate_hosted_supabase_connection_proof,
};

fn valid_fixture() -> ProtectedHostedFixtureSpec {
    ProtectedHostedFixtureSpec {
        hosted_proof_opt_in: true,
        endpoint_url: "https://hosted-disposable.example.supabase.co".to_string(),
        disposable_namespace: true,
        outside_git_tree: true,
        restrictive_file_mode_0600: true,
        distinct_allowed_principals: 2,
        denial_cases_present: REQUIRED_SUPABASE_DENIAL_CASES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
    }
}

fn valid_observation(mode: SupabaseConnectionMode) -> HostedConnectionModeObservation {
    HostedConnectionModeObservation {
        mode,
        receipt_version: EXPECTED_SUPABASE_RECEIPT_VERSION,
        observed_events: EXPECTED_SUPABASE_LIFECYCLE_EVENTS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        single_winner_claim_verified: true,
        atomic_task_event_rollback_verified: true,
        type_and_count_handling_verified: true,
        prepared_statement_behavior_verified: true,
        denials_verified: REQUIRED_SUPABASE_DENIAL_CASES
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        cleanup_verified_on_success: true,
        cleanup_verified_on_failure: true,
        secret_material_detected: false,
    }
}

#[test]
fn connection_mode_matrix_declares_direct_session_and_transaction_pooler_constraints() {
    let matrix = canonical_supabase_connection_mode_matrix();
    assert_eq!(matrix.len(), 3);

    let direct = matrix
        .iter()
        .find(|m| m.mode == SupabaseConnectionMode::Direct)
        .unwrap();
    assert_eq!(direct.support, ConnectionModeSupport::Supported);
    assert!(direct.named_prepared_statements_supported);
    assert!(direct.transaction_scoped_atomicity_supported);
    assert!(direct.session_level_locks_supported);

    let session = matrix
        .iter()
        .find(|m| m.mode == SupabaseConnectionMode::SessionPooler)
        .unwrap();
    assert_eq!(session.support, ConnectionModeSupport::Supported);
    assert!(session.named_prepared_statements_supported);

    let tx = matrix
        .iter()
        .find(|m| m.mode == SupabaseConnectionMode::TransactionPooler)
        .unwrap();
    assert_eq!(tx.support, ConnectionModeSupport::SupportedWithConstraints);
    assert!(!tx.named_prepared_statements_supported);
    assert!(tx.transaction_scoped_atomicity_supported);
    assert!(!tx.session_level_locks_supported);
}

#[test]
fn hosted_supabase_proof_preserves_unavailable_passed_and_failed_as_distinct_outcomes() {
    // 1. Without DECAPOD_SUPABASE_HOSTED_PROOF=1, outcome is strictly Unavailable (never Passed).
    let mut opt_out = valid_fixture();
    opt_out.hosted_proof_opt_in = false;
    let unavailable = evaluate_hosted_supabase_connection_proof(&opt_out, &[]);
    assert_eq!(
        unavailable.schema_version,
        SUPABASE_CONNECTION_MODES_SCHEMA_VERSION
    );
    assert_eq!(unavailable.outcome, HostedProofOutcome::Unavailable);
    assert!(unavailable.unavailable_reason.is_some());
    assert!(!unavailable.deterministic_cleanup_verified);

    // 2. Complete protected hosted run across all three modes yields Passed.
    let fixture = valid_fixture();
    let passed = evaluate_hosted_supabase_connection_proof(
        &fixture,
        &[
            valid_observation(SupabaseConnectionMode::Direct),
            valid_observation(SupabaseConnectionMode::SessionPooler),
            valid_observation(SupabaseConnectionMode::TransactionPooler),
        ],
    );
    assert_eq!(passed.outcome, HostedProofOutcome::Passed);
    assert_eq!(passed.verified_modes.len(), 3);
    assert!(passed.deterministic_cleanup_verified);
    assert!(passed.blockers.is_empty());
}

#[test]
fn hosted_supabase_proof_rejects_http_missing_cleanup_secret_leak_and_bad_event_ledger() {
    // 1. Plain HTTP endpoint fails closed.
    let mut http_fixture = valid_fixture();
    http_fixture.endpoint_url = "http://insecure.example.supabase.co".to_string();
    let r1 = evaluate_hosted_supabase_connection_proof(
        &http_fixture,
        &[valid_observation(SupabaseConnectionMode::Direct)],
    );
    assert_eq!(r1.outcome, HostedProofOutcome::Failed);
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "HOSTED_ENDPOINT_HTTPS_REQUIRED")
    );

    // 2. Missing failure-path deterministic cleanup fails closed.
    let mut no_fail_cleanup = valid_observation(SupabaseConnectionMode::TransactionPooler);
    no_fail_cleanup.cleanup_verified_on_failure = false;
    let r2 = evaluate_hosted_supabase_connection_proof(&valid_fixture(), &[no_fail_cleanup]);
    assert_eq!(r2.outcome, HostedProofOutcome::Failed);
    assert!(!r2.deterministic_cleanup_verified);
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "HOSTED_DETERMINISTIC_CLEANUP_INCOMPLETE:TransactionPooler")
    );

    // 3. Secret leakage or mismatched 5-event ledger sequence fails closed.
    let mut bad_obs = valid_observation(SupabaseConnectionMode::SessionPooler);
    bad_obs.secret_material_detected = true;
    bad_obs.observed_events = vec!["task.add".to_string(), "task.done".to_string()];
    let r3 = evaluate_hosted_supabase_connection_proof(&valid_fixture(), &[bad_obs]);
    assert_eq!(r3.outcome, HostedProofOutcome::Failed);
    assert!(
        r3.blockers
            .iter()
            .any(|b| b == "HOSTED_SECRET_LEAK_DETECTED:SessionPooler")
    );
    assert!(
        r3.blockers
            .iter()
            .any(|b| b == "HOSTED_EVENT_SEQUENCE_MISMATCH:SessionPooler")
    );
}
