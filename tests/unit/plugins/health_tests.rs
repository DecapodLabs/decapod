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
fn bounded_state_filter_scan_makes_forward_progress_without_skipping_claims() {
    let dir = tempdir().unwrap();
    let project_root = dir.path();
    let data_root = project_root.join(".decapod/data");
    std::fs::create_dir_all(&data_root).unwrap();
    std::fs::write(
        project_root.join(".decapod/config.toml"),
        "[repo]\nbackend = \"local\"\n",
    )
    .unwrap();
    initialize_health_db(&data_root).unwrap();

    // Seed 140 claims (> INSPECTION_MAX_SCAN_CLAIMS=128) where only c-000 and c-135 are VERIFIED.
    let conn = db::Connection::open(health_db_path(&data_root)).unwrap();
    for i in 0..140 {
        let id = format!("c-{i:03}");
        insert_health_claim(&conn, &id, &format!("subj-{i:03}"));
    }
    insert_health_proof(&conn, "p-000", "c-000", "1000Z", "pass", 60);
    insert_health_proof(&conn, "p-135", "c-135", "1000Z", "pass", 60);
    drop(conn);

    // Page 1 at t=1010: finds c-000, exhausts 128-claim scan budget at c-127, sets scan_limited=true.
    let p1 = list_claims_json_at(
        &HealthListQuery {
            after: None,
            kind: None,
            state: Some("VERIFIED".into()),
            subject: None,
            scope: None,
            limit: 4,
        },
        project_root,
        &data_root,
        1010,
    )
    .unwrap();
    assert_eq!(p1["evaluated_at_epoch_s"], 1010);
    assert_eq!(p1["claims"].as_array().unwrap().len(), 1);
    assert_eq!(p1["claims"][0]["claim_id"], "c-000");
    assert_eq!(p1["truncated"], true);
    assert_eq!(p1["scan_limited"], true);
    assert_eq!(p1["next_after"], "c-127");

    // Page 2 resumes from c-127 and finds c-135 without skipping or looping.
    let p2 = list_claims_json_at(
        &HealthListQuery {
            after: Some("c-127".into()),
            kind: None,
            state: Some("VERIFIED".into()),
            subject: None,
            scope: None,
            limit: 4,
        },
        project_root,
        &data_root,
        1010,
    )
    .unwrap();
    assert_eq!(p2["claims"].as_array().unwrap().len(), 1);
    assert_eq!(p2["claims"][0]["claim_id"], "c-135");
    assert_eq!(p2["truncated"], false);
    assert_eq!(p2["scan_limited"], false);
    assert!(p2["next_after"].is_null());

    // At t=1061 (past inclusive SLA boundary 1060), both claims transition to STALE under one clock.
    let stale = list_claims_json_at(
        &HealthListQuery {
            after: None,
            kind: None,
            state: Some("STALE".into()),
            subject: None,
            scope: None,
            limit: 4,
        },
        project_root,
        &data_root,
        1061,
    )
    .unwrap();
    assert_eq!(stale["claims"].as_array().unwrap().len(), 1);
    assert_eq!(stale["claims"][0]["claim_id"], "c-000");
    assert_eq!(stale["claims"][0]["reason_code"], "PROOF_EXPIRED");
}

#[test]
fn connection_health_never_uses_a_partially_read_history() {
    let (_dir, conn) = health_connection();
    insert_health_claim(&conn, "proof", "label");
    insert_health_proof(&conn, "latest", "proof", "1000Z", "pass", 500);

    conn.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<15000)
         INSERT INTO proof_events SELECT 'prior-' || i, 'proof', '900Z', 'test', 'fail', 0 FROM n",
        [],
    )
    .unwrap();

    let health = derive_health_from_connection(&conn, "proof", 1001)
        .unwrap()
        .unwrap();
    assert_eq!(health.1, HealthState::VERIFIED);

    conn.execute(
        "INSERT INTO proof_events VALUES ('corrupt', 'proof', '901Z', 'test', 'pass', 'invalid')",
        [],
    )
    .unwrap();
    assert!(matches!(
        derive_health_from_connection(&conn, "proof", 1001),
        Err(error::DecapodError::StorageError(
            db::Error::InvalidColumnType(5, _, _)
        ))
    ));
}

#[test]
fn claim_index_migration_replays_and_preserves_existing_proof_evidence() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let conn = db::Connection::open(health_db_path(&data)).unwrap();
    conn.execute(schemas::HEALTH_DB_SCHEMA_CLAIMS, []).unwrap();
    conn.execute(schemas::HEALTH_DB_SCHEMA_PROOF_EVENTS, [])
        .unwrap();
    insert_health_claim(&conn, "proof", "label");
    insert_health_proof(&conn, "retained", "proof", "1000Z", "pass", 500);
    let prior = derive_health_from_connection(&conn, "proof", 1001).unwrap();

    let migrate = crate::core::migration::all_migrations()
        .into_iter()
        .find(|migration| migration.id == "health.proof_events.claim_index.v001")
        .unwrap()
        .up;
    conn.execute(
        "CREATE INDEX idx_proof_events_claim_id ON proof_events(ts)",
        [],
    )
    .unwrap();
    assert!(
        migrate(dir.path())
            .unwrap_err()
            .to_string()
            .contains("HEALTH_PROOF_INDEX_INVALID")
    );
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001).unwrap(),
        prior
    );

    conn.execute("DROP INDEX idx_proof_events_claim_id", [])
        .unwrap();
    migrate(dir.path()).unwrap();
    migrate(dir.path()).unwrap();
    let index_column: String = conn
        .query_row(
            "SELECT name FROM pragma_index_info('idx_proof_events_claim_id')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_column, "claim_id");
    assert_eq!(
        derive_health_from_connection(&conn, "proof", 1001).unwrap(),
        prior
    );

    let store = tempdir().unwrap();
    initialize_health_db(store.path()).unwrap();
    let fresh = db::Connection::open(health_db_path(store.path())).unwrap();
    let index_column: String = fresh
        .query_row(
            "SELECT name FROM pragma_index_info('idx_proof_events_claim_id')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_column, "claim_id");
}

#[test]
fn query_plan_uses_claim_index_without_temp_btree_on_skewed_history() {
    let dir = tempdir().unwrap();
    initialize_health_db(dir.path()).unwrap();
    let conn = db::Connection::open(health_db_path(dir.path())).unwrap();
    insert_health_claim(&conn, "hot-claim", "hot");
    for i in 0..50 {
        let id = format!("cold-{i:03}");
        insert_health_claim(&conn, &id, &id);
        insert_health_proof(&conn, &format!("ev-cold-{i}"), &id, "1000Z", "pass", 600);
    }
    conn.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<2000)
         INSERT INTO proof_events SELECT 'hot-' || i, 'hot-claim', '900Z', 'ci', 'pass', 600 FROM n",
        [],
    )
    .unwrap();

    let mut details = Vec::new();
    conn.prepare(
        "EXPLAIN QUERY PLAN SELECT event_id, claim_id, ts, surface, result, sla_seconds FROM proof_events WHERE claim_id = ?1",
    )
    .unwrap()
    .try_for_each_row(params!["cold-025"], |row| {
        details.push(row.get::<_, String>(3)?);
        Ok(())
    })
    .unwrap();
    let joined = details.join(" | ");
    assert!(
        joined.contains("SEARCH proof_events USING INDEX idx_proof_events_claim_id (claim_id=?)"),
        "expected indexed claim_id search plan, got: {joined}"
    );
    assert!(
        !joined.contains("SCAN proof_events"),
        "unexpected full table scan: {joined}"
    );
    assert!(
        !joined.contains("USE TEMP B-TREE"),
        "unexpected temp B-tree sort: {joined}"
    );
}

fn reference_evaluate_health(
    claim_id: &str,
    events: &[ProofEvent],
    now_secs: i64,
) -> (HealthEvaluation, usize, Vec<String>) {
    if events.is_empty() {
        return (
            HealthEvaluation::asserted("NO_PROOF_EVENTS", "No proof events recorded"),
            0,
            Vec::new(),
        );
    }
    if events.iter().any(|event| event.claim_id != claim_id) {
        return (
            HealthEvaluation::asserted(
                "PROOF_CLAIM_MISMATCH",
                "Proof event belongs to a different claim",
            ),
            0,
            Vec::new(),
        );
    }
    let mut timed = Vec::with_capacity(events.len());
    for event in events {
        let Some(ts) = proof_timestamp(&event.ts) else {
            return (
                HealthEvaluation::asserted("INVALID_PROOF_TIMESTAMP", "Invalid proof timestamp"),
                0,
                Vec::new(),
            );
        };
        timed.push((ts, event));
    }
    let latest_ts = timed.iter().map(|(ts, _)| *ts).max().unwrap();
    if latest_ts > now_secs {
        return (
            HealthEvaluation::asserted(
                "PROOF_IN_FUTURE",
                "Latest proof timestamp is in the future",
            ),
            0,
            Vec::new(),
        );
    }
    let mut latest: Vec<&ProofEvent> = timed
        .iter()
        .filter(|(ts, _)| *ts == latest_ts)
        .map(|(_, ev)| *ev)
        .collect();
    latest.sort_by(|a, b| a.event_id.cmp(&b.event_id));
    let count = latest.len();
    let ids: Vec<String> = latest
        .iter()
        .take(INSPECTION_MAX_REFERENCES)
        .map(|ev| ev.event_id.clone())
        .collect();
    if latest.iter().any(|ev| ev.result == "fail") {
        return (
            HealthEvaluation {
                state: HealthState::CONTRADICTED,
                reason_code: "LATEST_PROOF_FAILED".into(),
                reason: format!("Latest proof failed at {latest_ts}Z"),
                applicable_proof_at: Some(latest_ts),
                freshness_until: None,
            },
            count,
            ids,
        );
    }
    if latest.iter().any(|ev| ev.result != "pass") {
        return (
            HealthEvaluation::asserted(
                "UNKNOWN_PROOF_RESULT",
                "Latest proof has an unknown result",
            ),
            0,
            Vec::new(),
        );
    }
    let mut earliest_expiry = i64::MAX;
    for pass in &latest {
        let Some(expiry) = latest_ts
            .checked_add(pass.sla_seconds)
            .filter(|_| pass.sla_seconds >= 0)
        else {
            return (
                HealthEvaluation::asserted("INVALID_PROOF_SLA", "Latest proof has an invalid SLA"),
                0,
                Vec::new(),
            );
        };
        earliest_expiry = earliest_expiry.min(expiry);
    }
    let (state, code, reason) = if now_secs > earliest_expiry {
        (
            HealthState::STALE,
            "PROOF_EXPIRED",
            format!("Last passing proof ({latest_ts}Z) expired SLA"),
        )
    } else {
        (
            HealthState::VERIFIED,
            "PROOF_VERIFIED",
            format!("Valid proof recorded at {latest_ts}Z"),
        )
    };
    (
        HealthEvaluation {
            state,
            reason_code: code.into(),
            reason,
            applicable_proof_at: Some(latest_ts),
            freshness_until: Some(earliest_expiry),
        },
        count,
        ids,
    )
}

#[test]
fn single_pass_reducer_matches_reference_evaluator_across_randomized_and_adversarial_histories() {
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next_u64 = || -> u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    let timestamps = [
        "9Z",
        "10Z",
        "010Z",
        "100Z",
        "1000Z",
        "1000",
        "1001Z",
        "",
        "bad",
        "-5Z",
        "9223372036854775808Z",
    ];
    let results = ["pass", "pass", "pass", "fail", "unknown", "PASS", ""];
    let slas = [0, 1, 5, 60, 3600, -1, i64::MAX, i64::MIN];

    for case in 0..5_000 {
        let len = (next_u64() % 18) as usize;
        let now_secs = 1000i64 + ((next_u64() % 10) as i64 - 2);
        let mut events = Vec::with_capacity(len);
        for idx in 0..len {
            let claim_id = if next_u64() % 40 == 0 {
                "other-claim"
            } else {
                "target-claim"
            };
            let ts = timestamps[(next_u64() as usize) % timestamps.len()];
            let result = results[(next_u64() as usize) % results.len()];
            let sla_seconds = slas[(next_u64() as usize) % slas.len()];
            events.push(ProofEvent {
                event_id: format!("ev-{:04}-{}", next_u64() % 9999, idx),
                claim_id: claim_id.to_string(),
                ts: ts.to_string(),
                surface: "fuzz".to_string(),
                result: result.to_string(),
                sla_seconds,
            });
        }

        let (ref_eval, ref_count, ref_ids) =
            reference_evaluate_health("target-claim", &events, now_secs);
        let mut history = ProofHistory::default();
        for ev in &events {
            history.observe_fields(
                "target-claim",
                Some(&ev.event_id),
                &ev.claim_id,
                &ev.ts,
                &ev.result,
                ev.sla_seconds,
            );
        }
        let (opt_eval, opt_count, opt_ids, scanned) = history.finish_with_evidence(now_secs);
        assert_eq!(opt_eval, ref_eval, "case {case} evaluation mismatch");
        assert_eq!(opt_count, ref_count, "case {case} count mismatch");
        assert_eq!(opt_ids, ref_ids, "case {case} event_ids mismatch");
        assert_eq!(scanned, events.len(), "case {case} scanned count mismatch");
    }
}

#[test]
fn get_all_health_matches_per_claim_derivation_across_skewed_claims_and_orphans() {
    let dir = tempdir().unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: dir.path().to_path_buf(),
    };
    initialize_health_db(&store.root).unwrap();
    policy::initialize_policy_db(&store.root).unwrap();
    let conn = db::Connection::open(health_db_path(&store.root)).unwrap();
    let now = crate::now_epoch_secs() as i64;
    let ts_old = format!("{}Z", now - 200);
    let ts_latest = format!("{}Z", now - 10);

    for id in ["c-empty", "c-fail-tie", "c-skew-pass", "c-stale"] {
        insert_health_claim(&conn, id, id);
    }
    // Skewed history on c-skew-pass: 500 old fails superseded by 1 fresh pass.
    for i in 0..500 {
        insert_health_proof(
            &conn,
            &format!("skew-old-{i}"),
            "c-skew-pass",
            &ts_old,
            "fail",
            60,
        );
    }
    insert_health_proof(&conn, "skew-fresh", "c-skew-pass", &ts_latest, "pass", 3600);
    // Tied pass + fail on c-fail-tie -> fail dominates.
    insert_health_proof(&conn, "tie-z-pass", "c-fail-tie", &ts_latest, "pass", 3600);
    insert_health_proof(&conn, "tie-a-fail", "c-fail-tie", &ts_latest, "fail", 3600);
    // Expired SLA on c-stale.
    insert_health_proof(&conn, "stale-pass", "c-stale", &ts_old, "pass", 50);
    // Orphan row with foreign keys disabled must not corrupt existing claims.
    conn.execute("PRAGMA foreign_keys = OFF", []).unwrap();
    insert_health_proof(&conn, "orphan-ev", "c-ghost", &ts_latest, "pass", 3600);

    let bulk = get_all_health(&store).unwrap();
    let expected: Vec<(String, HealthState, String)> =
        ["c-empty", "c-fail-tie", "c-skew-pass", "c-stale"]
            .into_iter()
            .map(|id| {
                derive_health_from_connection(&conn, id, now)
                    .unwrap()
                    .unwrap()
            })
            .collect();
    assert_eq!(bulk, expected);
    assert_eq!(bulk[0].1, HealthState::ASSERTED);
    assert_eq!(bulk[1].1, HealthState::CONTRADICTED);
    assert_eq!(bulk[2].1, HealthState::VERIFIED);
    assert_eq!(bulk[3].1, HealthState::STALE);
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
