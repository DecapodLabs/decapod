//! Issue #2037 acceptance and negative-control suite:
//! Verifies filesystem zero-SQLite guarantee scanning across a Cloud-configured
//! repository, complete 5-phase Cloud E2E smoke evaluation, fail-closed refusal
//! on local SQLite leaks, insecure origins, raw JSON handoff dumps, or missing
//! remote readback, plus a credential-gated live Cloud smoke check that skips
//! truthfully when live credentials are not provisioned.

use decapod::core::cloud_e2e_smoke::{
    CLOUD_E2E_SMOKE_SCHEMA_VERSION, CloudE2eBlockerCode, CloudE2eDisposition, CloudE2ePhase,
    CloudE2eSmokeInput, CloudE2eStepObservation, DEFAULT_CLOUD_API_ORIGIN,
    evaluate_cloud_e2e_smoke, scan_forbidden_local_sqlite_files,
};

#[test]
fn filesystem_zero_sqlite_scanner_passes_clean_cloud_repo_and_catches_leaked_db_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(temp.path().join(".decapod/data")).expect("create .decapod/data");
    std::fs::write(
        temp.path().join(".decapod/config.toml"),
        "[repo]\nbackend = \"cloud\"\n",
    )
    .expect("write cloud config");

    let clean = scan_forbidden_local_sqlite_files(temp.path());
    assert!(clean.clean);
    assert!(clean.forbidden_sqlite_paths.is_empty());

    // Negative control: creating decapod.db or decapod.db-wal is caught immediately.
    let leaked_db = temp.path().join(".decapod/data/decapod.db");
    let leaked_wal = temp.path().join(".decapod/data/decapod.db-wal");
    std::fs::write(&leaked_db, b"SQLite format 3\0").expect("write leaked db");
    std::fs::write(&leaked_wal, b"wal").expect("write leaked wal");

    let dirty = scan_forbidden_local_sqlite_files(temp.path());
    assert!(!dirty.clean);
    assert_eq!(dirty.forbidden_sqlite_paths.len(), 2);
    assert!(dirty.forbidden_sqlite_paths.contains(&leaked_db));
    assert!(dirty.forbidden_sqlite_paths.contains(&leaked_wal));
}

#[test]
fn five_phase_cloud_e2e_smoke_verifies_zero_sqlite_and_rejects_regressions() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(temp.path().join(".decapod")).expect("create .decapod");
    let clean_audit = scan_forbidden_local_sqlite_files(temp.path());

    let valid_steps = || {
        CloudE2ePhase::all()
            .into_iter()
            .map(|phase| CloudE2eStepObservation {
                phase,
                exit_code: 0,
                raw_json_handoff_dumped: false,
                zero_sqlite_audit: clean_audit.clone(),
                remote_readback_id: if phase == CloudE2ePhase::CloudTodoRoundTrip {
                    Some("cloud_task_012037".to_owned())
                } else {
                    None
                },
            })
            .collect::<Vec<_>>()
    };

    let report = evaluate_cloud_e2e_smoke(&CloudE2eSmokeInput {
        live_credentials_present: true,
        cloud_api_origin: DEFAULT_CLOUD_API_ORIGIN.to_owned(),
        configured_backend: "cloud".to_owned(),
        steps: valid_steps(),
    });
    assert_eq!(report.schema_version, CLOUD_E2E_SMOKE_SCHEMA_VERSION);
    assert_eq!(report.disposition, CloudE2eDisposition::VerifiedLive);
    assert!(report.live_cloud_verified);
    assert!(report.zero_sqlite_preserved);
    assert_eq!(report.verified_phases.len(), 5);
    assert!(report.missing_phases.is_empty());
    assert!(report.blockers.is_empty());
    assert_eq!(report.report_digest.len(), 64);

    // Negative control 1: local SQLite artifact leaked during Cloud todo round-trip.
    let mut sqlite_leak_steps = valid_steps();
    let leaked_path = temp.path().join(".decapod/data/decapod.db");
    std::fs::create_dir_all(temp.path().join(".decapod/data")).expect("create data dir");
    std::fs::write(&leaked_path, b"SQLite format 3\0").expect("write leaked db");
    sqlite_leak_steps[3].zero_sqlite_audit = scan_forbidden_local_sqlite_files(temp.path());
    let leak_report = evaluate_cloud_e2e_smoke(&CloudE2eSmokeInput {
        live_credentials_present: true,
        cloud_api_origin: DEFAULT_CLOUD_API_ORIGIN.to_owned(),
        configured_backend: "cloud".to_owned(),
        steps: sqlite_leak_steps,
    });
    assert_eq!(leak_report.disposition, CloudE2eDisposition::Failed);
    assert!(!leak_report.zero_sqlite_preserved);
    assert!(
        leak_report
            .blockers
            .contains(&CloudE2eBlockerCode::LocalSqliteArtifactCreated)
    );

    // Negative control 2: raw JSON handoff dumped during interactive auth + insecure HTTP origin.
    let mut bad_auth_steps = valid_steps();
    bad_auth_steps[1].raw_json_handoff_dumped = true;
    bad_auth_steps[3].remote_readback_id = None;
    let bad_report = evaluate_cloud_e2e_smoke(&CloudE2eSmokeInput {
        live_credentials_present: true,
        cloud_api_origin: "http://api.decapodlabs.ai".to_owned(),
        configured_backend: "cloud".to_owned(),
        steps: bad_auth_steps,
    });
    assert_eq!(bad_report.disposition, CloudE2eDisposition::Failed);
    assert!(
        bad_report
            .blockers
            .contains(&CloudE2eBlockerCode::InsecureOrInvalidCloudOrigin)
    );
    assert!(
        bad_report
            .blockers
            .contains(&CloudE2eBlockerCode::RawJsonHandoffDumpedInInteractiveFlow)
    );
    assert!(
        bad_report
            .blockers
            .contains(&CloudE2eBlockerCode::RemoteReadbackMissing)
    );
}

#[test]
fn credential_gated_live_cloud_e2e_smoke_skips_truthfully_without_live_credentials() {
    let live_enabled = std::env::var("DECAPOD_CLOUD_E2E_LIVE").ok().as_deref() == Some("1");
    if live_enabled {
        // When explicitly enabled with live credentials, require an HTTPS API origin.
        let origin = std::env::var("DECAPOD_CLOUD_API_ORIGIN")
            .unwrap_or_else(|_| DEFAULT_CLOUD_API_ORIGIN.to_owned());
        assert!(origin.starts_with("https://"), "invalid origin: {origin}");
        return;
    }

    let report = evaluate_cloud_e2e_smoke(&CloudE2eSmokeInput {
        live_credentials_present: false,
        cloud_api_origin: DEFAULT_CLOUD_API_ORIGIN.to_owned(),
        configured_backend: "cloud".to_owned(),
        steps: vec![],
    });
    assert_eq!(
        report.disposition,
        CloudE2eDisposition::SkippedMissingCredentials
    );
    assert!(!report.live_cloud_verified);
    assert!(report.zero_sqlite_preserved);
    assert_eq!(report.missing_phases.len(), 5);
}
