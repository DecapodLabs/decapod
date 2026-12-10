// Moved from src/decapod/plugins/health.rs
use super::*;
use crate::core::store::StoreKind;
use tempfile::tempdir;

#[test]
fn summary_observes_canonical_watcher_event_without_jsonl() {
    let dir = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    let ts = crate::core::time::now_epoch_z();
    events::append(
        &store.root,
        events::WATCHER,
        &serde_json::json!({
            "event_id": "watcher-health",
            "ts": ts,
            "event_type": "watcher.run",
            "actor": "watcher"
        }),
    )
    .unwrap();

    let summary = get_summary(&store).unwrap();
    assert_eq!(summary.watcher_last_run.as_deref(), Some(ts.as_str()));
    assert!(!summary.watcher_stale);
    assert!(!dir.path().join("watcher.events.jsonl").exists());
}

fn health_connection() -> (tempfile::TempDir, db::Connection) {
    let dir = tempdir().unwrap();
    let conn = db::Connection::open(dir.path().join("health-test.db")).unwrap();
    conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, []).unwrap();
    conn.execute(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS, [])
        .unwrap();
    conn.execute(schemas::HEALTH_DB_SCHEMA_HEALTH_CACHE, [])
        .unwrap();
    (dir, conn)
}

fn insert_health_claim(conn: &db::Connection, id: &str, subject: &str) {
    conn.execute(
        "INSERT INTO claims(id, subject, kind, provenance, created_at) VALUES(?1, ?2, 'FACT', NULL, '0Z')",
        params![id, subject],
    )
    .unwrap();
}

fn insert_health_proof(
    conn: &db::Connection,
    event_id: &str,
    claim_id: &str,
    ts: &str,
    result: &str,
    sla: i64,
) {
    conn.execute(
        "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) VALUES(?1, ?2, ?3, 'test', ?4, ?5)",
        params![event_id, claim_id, ts, result, sla],
    )
    .unwrap();
}

#[test]
fn connection_health_uses_proofs_without_reading_or_writing_cache() {
    let (_dir, conn) = health_connection();
    insert_health_claim(&conn, "proof", "Proof label");
    insert_health_proof(&conn, "pass", "proof", "1000Z", "pass", 10);

    let fresh = derive_health_from_connection(&conn, "proof", 1001)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.1, HealthState::VERIFIED);
    let cache_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM health_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(cache_count, 0);

    conn.execute(
        "INSERT INTO health_cache(claim_id, computed_state, reason, updated_at) VALUES('proof', 'CONTRADICTED', 'stale cache', '999Z')",
        [],
    )
    .unwrap();
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .unwrap(),
        fresh
    );
    conn.execute(
        "UPDATE health_cache SET computed_state = 'VERIFIED', reason = 'poisoned', updated_at = '1000Z' WHERE claim_id = 'proof'",
        [],
    )
    .unwrap();
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1011)
            .unwrap()
            .unwrap()
            .1,
        HealthState::STALE
    );
    insert_health_proof(&conn, "fail", "proof", "1001Z", "fail", 10);
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1002)
            .unwrap()
            .unwrap()
            .1,
        HealthState::CONTRADICTED
    );
    let cached: (String, String) = conn
        .query_row(
            "SELECT computed_state, reason FROM health_cache WHERE claim_id = 'proof'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(cached, ("VERIFIED".to_string(), "poisoned".to_string()));
}

#[test]
fn connection_health_does_not_need_a_cache_table_or_end_callers_transaction() {
    let (_dir, conn) = health_connection();
    conn.execute("DROP TABLE health_cache", []).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    insert_health_claim(&conn, "proof", "label");
    insert_health_proof(&conn, "pass", "proof", "1000Z", "pass", 10);
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .unwrap()
            .1,
        HealthState::VERIFIED
    );
    assert!(!conn.is_autocommit());
    assert!(!conn.has_table("health_cache").unwrap());
    conn.execute_batch("ROLLBACK").unwrap();
    assert!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .is_none()
    );
}

#[test]
fn connection_health_runs_on_a_read_only_connection() {
    let (dir, conn) = health_connection();
    insert_health_claim(&conn, "proof", "label");
    insert_health_proof(&conn, "pass", "proof", "1000Z", "pass", 10);
    drop(conn);
    let conn = db::Connection::open_with_flags(
        dir.path().join("health-test.db"),
        db::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .unwrap()
            .1,
        HealthState::VERIFIED
    );
}

#[test]
fn connection_health_prioritizes_exact_ids_and_rejects_ambiguous_subjects() {
    let (_dir, conn) = health_connection();
    insert_health_claim(&conn, "other", "exact");
    insert_health_claim(&conn, "exact", "unique label");
    insert_health_claim(&conn, "duplicate-a", "duplicate label");
    insert_health_claim(&conn, "duplicate-b", "duplicate label");
    insert_health_proof(&conn, "failure", "other", "1000Z", "fail", 60);
    insert_health_proof(&conn, "pass", "exact", "1000Z", "pass", 60);

    let exact = derive_health_from_connection(&conn, "exact", 1001)
        .unwrap()
        .unwrap();
    assert_eq!(exact.0, "exact");
    assert_eq!(exact.1, HealthState::VERIFIED);
    assert_eq!(
        derive_health_from_connection(&conn, "unique label", 1001)
            .unwrap()
            .unwrap(),
        exact
    );
    let error = derive_health_from_connection(&conn, "duplicate label", 1001).unwrap_err();
    assert!(error.to_string().contains("HEALTH_CLAIM_AMBIGUOUS"));
    assert!(
        derive_health_from_connection(&conn, "missing", 1001)
            .unwrap()
            .is_none()
    );
}

#[test]
fn connection_health_distinguishes_missing_tables_from_invalid_schemas() {
    let dir = tempdir().unwrap();
    let conn = db::Connection::open(dir.path().join("missing.db")).unwrap();
    assert!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .is_none()
    );
    assert!(!conn.has_table("claims").unwrap());
    conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, []).unwrap();
    insert_health_claim(&conn, "proof", "label");
    let missing_proofs = derive_health_from_connection(&conn, "proof", 1001)
        .unwrap()
        .unwrap();
    assert_eq!(missing_proofs.1, HealthState::ASSERTED);
    assert!(missing_proofs.2.contains("table is missing"));
    assert!(!conn.has_table("proof_events").unwrap());
    conn.execute("CREATE TABLE proof_events (claim_id TEXT)", [])
        .unwrap();
    conn.execute("INSERT INTO proof_events VALUES ('proof')", [])
        .unwrap();
    assert!(matches!(
        derive_health_from_connection(&conn, "proof", 1001),
        Err(error::DecapodError::StorageError(_))
    ));

    let bad_claims = db::Connection::open(dir.path().join("bad-claims.db")).unwrap();
    bad_claims
        .execute("CREATE TABLE claims (id TEXT PRIMARY KEY)", [])
        .unwrap();
    bad_claims
        .execute("INSERT INTO claims VALUES ('proof')", [])
        .unwrap();
    assert!(matches!(
        derive_health_from_connection(&bad_claims, "proof", 1001),
        Err(error::DecapodError::StorageError(_))
    ));
}

#[test]
fn connection_health_cached_verification_cannot_replace_missing_events() {
    let (_dir, conn) = health_connection();
    insert_health_claim(&conn, "proof", "label");
    conn.execute(
        "INSERT INTO health_cache(claim_id, computed_state, updated_at) VALUES('proof', 'VERIFIED', '1000Z')",
        [],
    )
    .unwrap();
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001)
            .unwrap()
            .unwrap()
            .1,
        HealthState::ASSERTED
    );
}

#[test]
fn public_health_get_and_list_use_current_proofs_and_cache_resolved_ids() {
    let dir = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    initialize_health_db(&store.root).unwrap();
    policy::initialize_policy_db(&store.root).unwrap();
    add_claim(&store, "proof", "label", "FACT", "test").unwrap();
    record_proof(&store, "proof", "test", "fail", 60).unwrap();
    let (state, reason) = get_health(&store, "label").unwrap();
    assert_eq!(state, HealthState::CONTRADICTED);
    assert_eq!(
        get_all_health(&store).unwrap(),
        vec![("proof".to_string(), state, reason)]
    );
    let conn = db::Connection::open(health_db_path(&store.root)).unwrap();
    let cached_id: String = conn
        .query_row("SELECT claim_id FROM health_cache", [], |row| row.get(0))
        .unwrap();
    assert_eq!(cached_id, "proof");
}

#[test]
fn issue_2196_ancillary_health_cache_degradation_does_not_block_verified_completion() {
    use crate::core::obligation;

    let dir = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    initialize_health_db(&store.root).unwrap();
    obligation::initialize_obligation_db(&store.root).unwrap();
    policy::initialize_policy_db(&store.root).unwrap();

    assert_eq!(
        ensure_claim(
            &store,
            "agent-2196",
            "proof.cache-test",
            "cache-test",
            "REQUIRED",
            ".decapod/config.toml"
        )
        .unwrap(),
        ClaimSyncOutcome::Created
    );
    assert_eq!(
        ensure_claim(
            &store,
            "agent-2196",
            "proof.cache-test",
            "cache-test",
            "REQUIRED",
            ".decapod/config.toml"
        )
        .unwrap(),
        ClaimSyncOutcome::AlreadyExistsIdempotent
    );
    let conflict = ensure_claim(
        &store,
        "agent-2196",
        "proof.cache-test",
        "cache-test",
        "REQUIRED",
        ".decapod/proofs.toml",
    )
    .unwrap_err();
    assert!(
        conflict.to_string().contains("PROOF_CLAIM_CONFLICT"),
        "{conflict}"
    );

    let invalid = ensure_claim(&store, "agent-2196", " ", "subj", "REQUIRED", "prov").unwrap_err();
    assert!(
        invalid.to_string().contains("PROOF_CLAIM_INVALID"),
        "{invalid}"
    );

    let now = crate::core::time::now_epoch_z();
    let input = ObservedProofRecordInput {
        operation_id: "op-cache-test-01",
        actor_id: "agent-2196",
        claim_id: "proof.cache-test",
        ts: &now,
        surface: "cargo test",
        result: "pass",
        sla_seconds: 3600,
        provenance: "observed_execution",
        scope: None,
        task_id: None,
        commit_sha: Some("deadbeef"),
        proof_definition_digest: Some("sha256:abc"),
        authority: Some(".decapod/config.toml"),
    };
    assert_eq!(
        record_observed_proof_with_operation_id(&store, &input).unwrap(),
        ProofObservationWriteOutcome::Recorded
    );
    assert_eq!(
        record_observed_proof_with_operation_id(&store, &input).unwrap(),
        ProofObservationWriteOutcome::AlreadyRecordedIdempotent
    );

    let obl_id = obligation::add_obligation(
        &store,
        "intent:cache-boundary",
        "medium",
        "",
        "proof.cache-test",
    )
    .unwrap();
    obligation::complete_obligation(&store, &obl_id, "commit-root-1").unwrap();

    // Inject failure ONLY on the ancillary non-authoritative health_cache projection.
    let conn = db::Connection::open(health_db_path(&store.root)).unwrap();
    conn.execute(
        "CREATE TRIGGER reject_health_cache BEFORE INSERT ON health_cache BEGIN SELECT RAISE(ABORT, 'injected_cache_failure'); END",
        [],
    )
    .unwrap();
    drop(conn);

    // Authoritative read still returns VERIFIED and truthfully reports projection degradation.
    let read = get_health_with_projection_status(&store, "proof.cache-test").unwrap();
    assert_eq!(read.state, HealthState::VERIFIED);
    let deg = read
        .projection_degradation
        .expect("ancillary projection degradation must be reported");
    assert_eq!(deg.projection, "health_cache");
    assert!(deg.authoritative_complete);
    assert!(deg.degraded);
    assert!(
        deg.error.contains("HEALTH_CACHE_PROJECTION_DEGRADED"),
        "{}",
        deg.error
    );

    // Obligation readiness remains MET (never falsely blocked by ancillary cache degradation).
    let obl_status = obligation::derive_obligation_status(&store, &obl_id).unwrap();
    assert!(obl_status.proofs_satisfied);
    assert_eq!(obl_status.derived_status, obligation::ObligationStatus::Met);
}
