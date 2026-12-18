//! Integration and negative-control tests for Dactyl pilot fresh Cloud sign-in and task routing (#1859).

use decapod::core::dactyl_pilot_routing::{
    DACTYL_PILOT_ROUTING_SCHEMA_VERSION, DactylPilotObservation, DactylPilotVerdict,
    MixedWorktreeRoutingObservation, WorktreeBackendRoute, contains_pilot_sensitive_material,
    evaluate_dactyl_pilot_routing, sha256_file_if_present,
};
use std::fs;
use tempfile::TempDir;

fn valid_pilot_observation(store_digest: Option<String>) -> DactylPilotObservation {
    DactylPilotObservation {
        cli_version: "0.194.1".to_string(),
        fresh_session_initiated_github_signin: true,
        completion_resumed_server_authorized_project: true,
        server_authorized_project_id: "proj_dactyl_pilot_opaque_01".to_string(),
        new_process_reused_scoped_custody: true,
        cloud_denial_returned_explicit_error: true,
        cloud_denial_error_code: "CLOUD_REPOSITORY_NOT_AUTHORIZED".to_string(),
        canonical_local_store_sha256_before: store_digest.clone(),
        canonical_local_store_sha256_after: store_digest.clone(),
        mixed_worktree: MixedWorktreeRoutingObservation {
            main_root_backend: WorktreeBackendRoute::Local,
            worktree_configured_backend: WorktreeBackendRoute::Cloud,
            observed_effective_route: WorktreeBackendRoute::Cloud,
            main_root_local_store_sha256_before: store_digest.clone(),
            main_root_local_store_sha256_after: store_digest,
        },
        redacted_evidence_notes: vec![
            "Fresh session initiated GitHub OAuth sign-in via browser handoff".to_string(),
            "New process reused repository-scoped custody cleanly".to_string(),
        ],
    }
}

#[test]
fn dactyl_pilot_verifies_signin_custody_reuse_mixed_worktree_and_real_sqlite_immutability() {
    let tmp = TempDir::new().expect("temp dir");
    let local_db = tmp.path().join(".decapod/data/decapod.db");
    fs::create_dir_all(local_db.parent().unwrap()).expect("create data dir");
    fs::write(&local_db, b"canonical-local-sqlite-sentinel-bytes").expect("write sentinel db");

    let before = sha256_file_if_present(&local_db).expect("hash before");
    let after = sha256_file_if_present(&local_db).expect("hash after");
    assert!(before.is_some());
    assert_eq!(before, after);

    let obs = valid_pilot_observation(before);
    let report = evaluate_dactyl_pilot_routing(&obs);
    assert_eq!(report.schema_version, DACTYL_PILOT_ROUTING_SCHEMA_VERSION);
    assert_eq!(report.verdict, DactylPilotVerdict::Passed);
    assert!(report.local_store_unmutated);
    assert!(report.mixed_worktree_routing_verified);
    assert!(report.evidence_hygiene_verified);
    assert!(report.blockers.is_empty());
}

#[test]
fn dactyl_pilot_rejects_local_store_mutation_and_mixed_worktree_misrouting() {
    let tmp = TempDir::new().expect("temp dir");
    let local_db = tmp.path().join("decapod.db");
    fs::write(&local_db, b"before-bytes").expect("write before");
    let before = sha256_file_if_present(&local_db).expect("hash before");
    fs::write(&local_db, b"mutated-on-cloud-denial").expect("write after");
    let after = sha256_file_if_present(&local_db).expect("hash after");

    // 1. Canonical local store mutated during Cloud denial fails closed.
    let mut mutated = valid_pilot_observation(before.clone());
    mutated.canonical_local_store_sha256_after = after;
    let r1 = evaluate_dactyl_pilot_routing(&mutated);
    assert_eq!(r1.verdict, DactylPilotVerdict::Failed);
    assert!(!r1.local_store_unmutated);
    assert!(
        r1.blockers
            .iter()
            .any(|b| b == "PILOT_CANONICAL_LOCAL_STORE_MUTATED_ON_CLOUD_DENIAL")
    );

    // 2. Mixed-worktree (#1777) misrouting Cloud worktree back to Local fails closed.
    let mut misrouted = valid_pilot_observation(before);
    misrouted.mixed_worktree.observed_effective_route = WorktreeBackendRoute::Local;
    let r2 = evaluate_dactyl_pilot_routing(&misrouted);
    assert_eq!(r2.verdict, DactylPilotVerdict::Failed);
    assert!(!r2.mixed_worktree_routing_verified);
    assert!(
        r2.blockers
            .iter()
            .any(|b| b == "PILOT_MIXED_WORKTREE_ROUTE_MISMATCH")
    );
}

#[test]
fn dactyl_pilot_rejects_exposed_credentials_and_oauth_callback_urls() {
    assert!(contains_pilot_sensitive_material(
        "http://127.0.0.1:41234/oauth/callback?code=abc123"
    ));
    assert!(contains_pilot_sensitive_material("dpc_at_secret_token"));
    assert!(!contains_pilot_sensitive_material(
        "CLOUD_REPOSITORY_NOT_AUTHORIZED"
    ));

    let mut leaky = valid_pilot_observation(Some("a".repeat(64)));
    leaky
        .redacted_evidence_notes
        .push("redirected to http://127.0.0.1:9999/auth/callback?code=secret".to_string());
    let report = evaluate_dactyl_pilot_routing(&leaky);
    assert_eq!(report.verdict, DactylPilotVerdict::Failed);
    assert!(!report.evidence_hygiene_verified);
    assert!(
        report
            .blockers
            .iter()
            .any(|b| b == "PILOT_CREDENTIAL_OR_CALLBACK_URL_EXPOSED")
    );
}
