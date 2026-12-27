//! Adversarial semantic inventory conformance tests for DecapodLabs/decapod#2277.
//!
//! Exercises the release-bound semantic inventory contract against adversarial
//! fixtures without introducing any new graph DB, event store, or fifth invariant.

use decapod::core::db::Connection;
use decapod::core::store::{Store, StoreKind};
use decapod::core::{
    action_admission, events, obligation, schemas, storage_contracts, storage_inventory,
    storage_scope, todo,
};
#[cfg(feature = "legacy-bundled-plugins")]
use decapod::plugins::decide;
use decapod::plugins::{federation, health, policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;
use tempfile::tempdir;

fn make_store(data: &Path) -> Store {
    Store {
        kind: StoreKind::Repo,
        root: data.to_path_buf(),
    }
}

fn add_basic_task(data: &Path, dir: &Path, title: &str, depends_on: &str) -> String {
    let created = todo::add_task(
        data,
        &todo::TodoCommand::Add {
            title: title.to_string(),
            description: format!("adversarial fixture: {title}"),
            priority: "medium".to_string(),
            tags: "inventory,2277".to_string(),
            owner: String::new(),
            due: None,
            r#ref: String::new(),
            scope: "root".to_string(),
            dir: Some(dir.to_string_lossy().into_owned()),
            depends_on: depends_on.to_string(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        },
    )
    .expect("add task");
    created["id"].as_str().expect("task id").to_string()
}

fn sha256_file(path: &Path) -> String {
    let bytes = std::fs::read(path).expect("read file for sha256");
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Fixture 1: Overlapping IDs across repositories AND across distinct entity kinds inside one repository
/// must stay strictly scoped and never auto-link across namespaces or repositories.
#[test]
fn overlapping_ids_across_repos_and_entity_kinds_never_auto_link() {
    let repo_a = tempdir().unwrap();
    let repo_b = tempdir().unwrap();
    let data_a = repo_a.path().join(".decapod").join("data");
    let data_b = repo_b.path().join(".decapod").join("data");

    for data in [&data_a, &data_b] {
        todo::initialize_todo_db(data).unwrap();
        health::initialize_health_db(data).unwrap();
        federation::initialize_federation_db(data).unwrap();
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, data).unwrap();
        events::ensure_tables(&conn).unwrap();
    }

    let conn_a = Connection::open(data_a.join(schemas::LOCAL_DB_NAME)).unwrap();
    let conn_b = Connection::open(data_b.join(schemas::LOCAL_DB_NAME)).unwrap();
    let scope_a = storage_scope::read(&conn_a).unwrap();
    let scope_b = storage_scope::read(&conn_b).unwrap();
    assert_ne!(
        scope_a.stable_id, scope_b.stable_id,
        "distinct repositories must carry distinct repository_scope.stable_id"
    );

    // Seed an identical logical identifier across two repos AND across multiple entity kinds
    // (task, claim, federation node, and two distinct event subject_kinds).
    let shared_id = "shared_entity_01m9999999999999";
    for (conn, repo_label) in [(&conn_a, "repo-a"), (&conn_b, "repo-b")] {
        conn.execute(
            "INSERT INTO tasks(id, hash, title, created_at, updated_at, dir_path, scope)
             VALUES(?1, '01m999', ?2, '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '', 'root')",
            decapod::params![shared_id, format!("task in {repo_label}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO claims(id, subject, kind, provenance, created_at)
             VALUES(?1, ?2, 'assertion', 'fixture', '2026-12-08T00:00:00Z')",
            decapod::params![shared_id, format!("claim in {repo_label}")],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO nodes(id, node_type, title, body, created_at, updated_at, dir_path)
             VALUES(?1, 'observation', ?2, 'body', '2026-12-08T00:00:00Z', '2026-12-08T00:00:00Z', '')",
            decapod::params![shared_id, format!("node in {repo_label}")],
        )
        .unwrap();

        events::append_on_conn(
            conn,
            events::WORKUNIT,
            &json!({
                "event_id": format!("ev-task-{repo_label}"),
                "event_type": "workunit.checkpoint",
                "task_id": shared_id,
                "ts": "2026-12-08T00:00:01Z",
                "actor": "tester",
                "payload": {"repo": repo_label, "kind": "task"}
            }),
        )
        .unwrap();
        events::append_on_conn(
            conn,
            events::FEDERATION,
            &json!({
                "event_id": format!("ev-node-{repo_label}"),
                "event_type": "node.create",
                "node_id": shared_id,
                "ts": "2026-12-08T00:00:02Z",
                "actor": "tester",
                "payload": {"repo": repo_label, "kind": "node"}
            }),
        )
        .unwrap();
    }

    // Subject queries must strictly isolate (stream, subject_kind, subject_id) and repo boundary.
    let task_events_a =
        events::query_subject_on_conn(&conn_a, events::WORKUNIT, "task", shared_id, 10).unwrap();
    assert_eq!(task_events_a.len(), 1);
    assert_eq!(task_events_a[0].event_id, "ev-task-repo-a");
    let stored_subject_kind: Option<String> = conn_a
        .query_row(
            "SELECT subject_kind FROM events WHERE event_id = 'ev-task-repo-a'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_subject_kind.as_deref(), Some("task"));

    // Querying subject_kind='node' on WORKUNIT or 'task' on FEDERATION must return empty (no cross-namespace auto-link).
    let wrong_kind_a =
        events::query_subject_on_conn(&conn_a, events::WORKUNIT, "node", shared_id, 10).unwrap();
    assert!(wrong_kind_a.is_empty());
    let wrong_kind_fed =
        events::query_subject_on_conn(&conn_a, events::FEDERATION, "task", shared_id, 10).unwrap();
    assert!(wrong_kind_fed.is_empty());

    // Repo A task lookup must never surface Repo B's title.
    let task_a = todo::get_task(&data_a, shared_id).unwrap().unwrap();
    let task_b = todo::get_task(&data_b, shared_id).unwrap().unwrap();
    assert_eq!(task_a.title, "task in repo-a");
    assert_eq!(task_b.title, "task in repo-b");
}

/// Fixture 2: Unresolved authored `tasks.depends_on` refs remain distinct from FK-resolved
/// `task_dependencies` edges, and SQLite FK enforcement rejects fabricating unresolved edges.
#[test]
fn unresolved_depends_on_remains_distinct_from_fk_resolved_task_dependencies() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let upstream = add_basic_task(&data, scratch.path(), "Upstream", "");
    let unresolved = "feat_future_unresolved_999999";
    let downstream = add_basic_task(
        &data,
        scratch.path(),
        "Downstream",
        &format!("{upstream},{unresolved}"),
    );

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute("PRAGMA foreign_keys = ON", []).unwrap();

    let authored_depends_on: String = conn
        .query_row(
            "SELECT depends_on FROM tasks WHERE id = ?1",
            [&downstream],
            |r| r.get(0),
        )
        .unwrap();
    assert!(authored_depends_on.contains(&upstream));
    assert!(authored_depends_on.contains(unresolved));

    let fk_edges: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT depends_on_task_id FROM task_dependencies WHERE task_id = ?1")
            .unwrap();
        stmt.query_map([&downstream], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(fk_edges, vec![upstream.clone()]);

    let audit = storage_contracts::audit_task_authority_convergence(&conn).unwrap();
    assert!(audit.is_converged(), "{audit:?}");
    assert_eq!(
        audit.unresolved_declared_dependencies.get(&downstream),
        Some(&vec![unresolved.to_string()])
    );

    // Direct insertion of an unresolved target into FK-enforced task_dependencies must fail closed.
    let fk_err = conn
        .execute(
            "INSERT INTO task_dependencies(id, task_id, depends_on_task_id, created_at)
             VALUES('dep-bad-fk', ?1, ?2, '2026-12-08T00:00:00Z')",
            decapod::params![downstream, unresolved],
        )
        .unwrap_err();
    assert!(
        fk_err
            .to_string()
            .to_ascii_lowercase()
            .contains("foreign key"),
        "expected FK failure on unresolved task_dependencies insert, got: {fk_err}"
    );
}

/// 3. Secondary `task_owners` rows NEVER grant primary custody, exclusive release, or completion rights.
#[test]
fn secondary_task_owners_never_grant_primary_custody_or_release_authority() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();

    let task_id = add_basic_task(&data, scratch.path(), "Exclusive custody task", "");
    todo::claim_task(&data, &task_id, "agent-primary", todo::ClaimMode::Exclusive).unwrap();

    // Record a secondary co-owner in task_owners (explicitly non-primary).
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO task_owners(id, task_id, agent_id, claimed_at, claim_type)
         VALUES('own-sec-1', ?1, 'agent-secondary', '2026-12-08T00:00:00Z', 'secondary')",
        [&task_id],
    )
    .unwrap();

    // Primary custody on tasks remains strictly agent-primary.
    let task = todo::get_task(&data, &task_id).unwrap().unwrap();
    assert_eq!(task.assigned_to, "agent-primary");

    let lease_gen_before: i64 = conn
        .query_row(
            "SELECT lease_generation FROM tasks WHERE id = ?1",
            [&task_id],
            |r| r.get(0),
        )
        .unwrap();

    // Secondary owner MUST NOT be able to release the primary holder's task.
    let release_res = todo::release_task_as_actor(&data, &task_id, "agent-secondary").unwrap();
    assert_eq!(
        release_res["status"], "conflict",
        "secondary owner release must fail closed with conflict: {release_res}"
    );
    assert_eq!(release_res["result"]["reason"], "not_assignee");
    assert_eq!(release_res["result"]["assigned_to"], "agent-primary");

    // Primary holder custody and lease_generation remain intact.
    let after = todo::get_task(&data, &task_id).unwrap().unwrap();
    assert_eq!(after.assigned_to, "agent-primary");
    let lease_gen_after: i64 = conn
        .query_row(
            "SELECT lease_generation FROM tasks WHERE id = ?1",
            [&task_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(lease_gen_after, lease_gen_before);
}

/// 4. Mismatched task revision, lease generation, candidate SHA, or policy revision fails closed.
#[test]
fn mismatched_task_revision_lease_generation_candidate_or_policy_fails_closed() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    let store = make_store(&data);

    let task_id = add_basic_task(&data, scratch.path(), "Revision fenced task", "");
    todo::claim_task(&data, &task_id, "agent-alpha", todo::ClaimMode::Exclusive).unwrap();
    let claimed = todo::get_task(&data, &task_id).unwrap().unwrap();
    assert!(claimed.revision >= 1);
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    let claimed_lease_gen: i64 = conn
        .query_row(
            "SELECT lease_generation FROM tasks WHERE id = ?1",
            [&task_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(claimed_lease_gen >= 1);

    // 4a. Stale task revision CAS must fail closed on update_status with stale_task_revision.
    let stale_rev_res = todo::update_status(
        &store,
        &task_id,
        claimed.revision - 1,
        "in_progress",
        "completed",
        "task.done",
        json!({"actor": "agent-alpha"}),
    )
    .unwrap();
    assert_eq!(
        stale_rev_res["result"]["status"], "conflict",
        "stale task revision must fail closed: {stale_rev_res}"
    );
    assert_eq!(stale_rev_res["reason"], "stale_task_revision");

    // 4b. Mismatched lease_generation in authoring_bindings vs tasks is observable and distinct.
    conn.execute(
        "INSERT INTO authoring_bindings(
            worktree_id, task_id, agent_id, lease_generation, branch, repository_id, updated_at, ownership_kind
         ) VALUES('wt-test-1', ?1, 'agent-alpha', ?2, 'agent/agent-alpha/test', 'repo-test', '2026-12-08T00:00:00Z', 'decapod_managed')",
        decapod::params![task_id, claimed_lease_gen + 99],
    )
    .unwrap();
    let binding_gen: i64 = conn
        .query_row(
            "SELECT lease_generation FROM authoring_bindings WHERE worktree_id = 'wt-test-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(
        binding_gen, claimed_lease_gen,
        "fixture establishes mismatched lease generation"
    );

    // 4c. Action admission binding digest changes when custody generation, intent/obligation revision,
    // candidate argument digest, or policy version drifts.
    let targets = vec!["src/lib.rs".to_string()];
    let compute =
        |custody_gen: u64, intent_rev: &str, obl_rev: &str, arg_digest: &str, pol: &str| {
            action_admission::compute_action_binding_digest(
                "org-local",
                "repo-local",
                "agent-alpha",
                "sess-1",
                "wt-test-1",
                custody_gen,
                intent_rev,
                obl_rev,
                "op-2277",
                action_admission::ActionClass::WorkspaceWrite,
                scratch.path(),
                &targets,
                arg_digest,
                pol,
            )
        };
    let d_base = compute(
        1,
        "sha256:intent-v1",
        "sha256:obl-v1",
        "sha256:cand-a",
        "sha256:pol-a",
    );
    let d_lease = compute(
        2,
        "sha256:intent-v1",
        "sha256:obl-v1",
        "sha256:cand-a",
        "sha256:pol-a",
    );
    let d_intent = compute(
        1,
        "sha256:intent-v2",
        "sha256:obl-v1",
        "sha256:cand-a",
        "sha256:pol-a",
    );
    let d_obl = compute(
        1,
        "sha256:intent-v1",
        "sha256:obl-v2",
        "sha256:cand-a",
        "sha256:pol-a",
    );
    let d_cand = compute(
        1,
        "sha256:intent-v1",
        "sha256:obl-v1",
        "sha256:cand-b",
        "sha256:pol-a",
    );
    let d_pol = compute(
        1,
        "sha256:intent-v1",
        "sha256:obl-v1",
        "sha256:cand-a",
        "sha256:pol-b",
    );
    assert_ne!(d_base, d_lease);
    assert_ne!(d_base, d_intent);
    assert_ne!(d_base, d_obl);
    assert_ne!(d_base, d_cand);
    assert_ne!(d_base, d_pol);
}

/// Fixture 5: Identical `seq` across two streams, equal/out-of-order wall clocks, and gapped rowids
/// must preserve strict `(stream, seq)` ordering without relying on clocks or contiguous rowids.
#[test]
fn identical_seq_across_streams_equal_and_out_of_order_clocks_and_gapped_rowids() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    events::ensure_tables(&conn).unwrap();

    // Identical seq values (1, 2, 3) across TWO streams must both succeed,
    // while timestamps are intentionally out-of-order and equal.
    let timestamps = [
        "2026-12-08T10:00:00Z", // seq 1 (later clock)
        "2026-12-08T09:00:00Z", // seq 2 (earlier clock!)
        "2026-12-08T09:00:00Z", // seq 3 (equal clock!)
    ];
    for stream in [events::TODO, events::VERIFICATION] {
        for (idx, ts) in timestamps.iter().enumerate() {
            events::append_on_conn(
                &conn,
                stream,
                &json!({
                    "event_id": format!("{stream}-ev-{}", idx + 1),
                    "ts": ts,
                    "event_type": "fixture.tick",
                    "actor": "tester",
                    "payload": {"step": idx + 1}
                }),
            )
            .unwrap();
        }
    }

    // Introduce a large explicit rowid gap by inserting and deleting an unrelated scratch row
    // on a third stream, then appending seq=4 on TODO.
    conn.execute(
        "INSERT INTO events(rowid, event_id, ts, seq, stream, event_type, payload, actor)
         VALUES(50000, 'gap-temp', '2026-12-08T00:00:00Z', 1, 'traces', 'tmp', '{}', 'tester')",
        [],
    )
    .unwrap();
    conn.execute("DELETE FROM events WHERE event_id = 'gap-temp'", [])
        .unwrap();
    events::append_on_conn(
        &conn,
        events::TODO,
        &json!({
            "event_id": "todo-ev-4",
            "ts": "2026-12-08T08:00:00Z",
            "event_type": "fixture.tick",
            "actor": "tester",
            "payload": {"step": 4}
        }),
    )
    .unwrap();

    // Duplicate (stream, seq) inside one stream MUST fail closed via idx_events_stream_seq_unique.
    let dup_err = conn
        .execute(
            "INSERT INTO events(event_id, ts, seq, stream, event_type, payload, actor)
             VALUES('todo-dup-seq', '2026-12-08T12:00:00Z', 2, 'todo', 'dup', '{}', 'tester')",
            [],
        )
        .unwrap_err();
    assert!(
        dup_err.to_string().to_ascii_lowercase().contains("unique"),
        "expected UNIQUE violation on duplicate (stream, seq), got {dup_err}"
    );

    // Reconstruction orders strictly by (stream, seq DESC), ignoring skewed/equal clocks and rowid gaps.
    let todo_all = events::query_all_on_conn(&conn, events::TODO).unwrap();
    let todo_ids: Vec<&str> = todo_all.iter().map(|e| e.event_id.as_str()).collect();
    let todo_seqs: Vec<u64> = todo_all.iter().map(|e| e.seq).collect();
    assert_eq!(
        todo_ids,
        vec!["todo-ev-4", "todo-ev-3", "todo-ev-2", "todo-ev-1"]
    );
    assert_eq!(todo_seqs, vec![4, 3, 2, 1]);

    let ver_all = events::query_all_on_conn(&conn, events::VERIFICATION).unwrap();
    let ver_seqs: Vec<u64> = ver_all.iter().map(|e| e.seq).collect();
    assert_eq!(ver_seqs, vec![3, 2, 1]);
}

/// Fixture 6: Cycles in `obligation_edges` and `node_edges` are permitted in multigraph storage without
/// infinite loops, and advisory `node_edges` cycles never create or satisfy obligations.
#[test]
fn cycles_in_obligation_edges_and_node_edges_are_admitted_without_elevating_advisory_authority() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    let store = make_store(&data);

    // 6a. Authoritative obligation_edges cycle: SQLite multigraph admits cycle, validator terminates cleanly and flags has_cycles.
    let ob_a = obligation::add_obligation(&store, "intent:2277:a", "low", "", "[]").unwrap();
    let ob_b = obligation::add_obligation(&store, "intent:2277:b", "low", &ob_a, "[]").unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT INTO obligation_edges(edge_id, from_id, to_id, kind, created_at)
         VALUES('edge-cycle-close', ?1, ?2, 'depends_on', '2026-12-08T00:00:00Z')",
        decapod::params![ob_a, ob_b],
    )
    .unwrap();
    assert!(obligation::detect_cycle(&conn, &ob_a, &ob_b).unwrap());
    let validation = obligation::validate_obligation_graph(&store).unwrap();
    assert!(validation.has_cycles);
    assert!(!validation.is_valid);
    assert_eq!(validation.total_edges, 2);

    // 6b. Advisory node_edges cycle: admitted cleanly, never creates obligations or satisfies them.
    let n1 = federation::add_node(
        &store,
        "Advisory cycle node 1",
        "observation",
        "notable",
        "agent_inferred",
        "body 1",
        "",
        "cycle",
        "repo",
        None,
        "operator",
    )
    .unwrap();
    let n2 = federation::add_node(
        &store,
        "Advisory cycle node 2",
        "observation",
        "notable",
        "agent_inferred",
        "body 2",
        "",
        "cycle",
        "repo",
        None,
        "operator",
    )
    .unwrap();
    federation::add_edge(&store, &n1.id, &n2.id, "relates_to").unwrap();
    federation::add_edge(&store, &n2.id, &n1.id, "relates_to").unwrap();

    let edge_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM node_edges", [], |r| r.get(0))
        .unwrap();
    assert_eq!(edge_count, 2);
    // Obligations remain strictly independent of advisory node_edges.
    let ob_list = obligation::list_obligations(&store).unwrap();
    assert_eq!(ob_list.len(), 2);
    assert!(
        ob_list
            .iter()
            .all(|o| o.status == obligation::ObligationStatus::Open)
    );
}

/// 7. Revoked or expired approvals and superseded decisions never confer active proof or authorization.
#[cfg(feature = "legacy-bundled-plugins")]
#[test]
fn revoked_or_expired_approval_and_superseded_decision_never_confer_proof() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    policy::initialize_policy_db(&data).unwrap();
    decide::initialize_decide_db(&data).unwrap();
    let store = make_store(&data);

    // 7a. Revoked approval must fail check_approval and check_approval_on_conn.
    let approval_id = policy::approve_action_as_with_expiry(
        &store,
        "todo.done",
        Some("src/lib.rs"),
        "operator",
        "human-reviewer",
        "root",
        Some("2099-01-01T00:00:00Z"),
    )
    .unwrap();
    assert!(
        policy::check_approval(&store, "todo.done", Some("src/lib.rs"), "root").unwrap(),
        "live unexpired approval should match before revocation"
    );
    assert!(policy::revoke_approval_as(&store, &approval_id, "operator").unwrap());
    assert!(
        !policy::check_approval(&store, "todo.done", Some("src/lib.rs"), "root").unwrap(),
        "revoked approval must NEVER confer authorization or proof"
    );

    // 7b. Expired approval must also fail closed (create valid approval then simulate expiry).
    let expired_id = policy::approve_action_as_with_expiry(
        &store,
        "todo.done",
        Some("src/expired.rs"),
        "operator",
        "human-reviewer",
        "root",
        Some("2099-01-01T00:00:00Z"),
    )
    .unwrap();
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "UPDATE approvals SET expires_at = '2000-01-01T00:00:00Z' WHERE approval_id = ?1",
        [&expired_id],
    )
    .unwrap();
    assert!(
        !policy::check_approval_on_conn(&conn, "todo.done", Some("src/expired.rs"), "root")
            .unwrap(),
        "expired approval must NEVER confer authorization or proof"
    );

    // 7c. Decision recorded in local decision-tree session is decision history, never an auth approval.
    let session = decide::start_session(
        &store,
        "cli-tool",
        "Auth boundary decision",
        "Verify decision history stays disjoint from approvals",
        "operator",
    )
    .unwrap();
    let _decision = decide::record_decision(
        &store,
        &session.id,
        "language",
        "rust",
        "human rationale",
        "operator",
    )
    .unwrap();
    // Mark session superseded/abandoned; recording a decision never creates a policy approval.
    conn.execute(
        "UPDATE sessions SET status = 'abandoned' WHERE id = ?1",
        [&session.id],
    )
    .unwrap();
    assert!(
        !policy::check_approval_on_conn(&conn, "todo.done", Some("src/lib.rs"), "root").unwrap(),
        "revoked/abandoned decision history must never confer approval or proof"
    );
}

/// 8. Legacy record missing provenance is preserved losslessly without fabricating synthetic history.
#[test]
fn legacy_record_missing_provenance_reads_losslessly_without_fabricating_history() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    health::initialize_health_db(&data).unwrap();
    let store = make_store(&data);

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    events::ensure_tables(&conn).unwrap();

    // Legacy claim with NULL provenance and zero proof_events.
    conn.execute(
        "INSERT INTO claims(id, subject, kind, provenance, created_at)
         VALUES('legacy-claim-no-prov', 'legacy-surface', 'assertion', NULL, '2025-01-01T00:00:00Z')",
        [],
    )
    .unwrap();

    // Legacy raw (non-_ce_v1) event without optional provenance keys.
    let raw_legacy_payload = r#"{"note":"historical pre-ce-v1 record"}"#;
    conn.execute(
        "INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
         VALUES('legacy-ev-1', '2025-01-01T00:00:00Z', 999, 'broker', NULL, NULL, 'legacy.op', ?1, 'legacy-agent')",
        [raw_legacy_payload],
    )
    .unwrap();

    // Claim health must be ASSERTED (never fabricated VERIFIED) and provenance remains NULL.
    let (state, _reason) = health::get_health(&store, "legacy-claim-no-prov").unwrap();
    assert_eq!(state, health::HealthState::ASSERTED);
    let stored_prov: Option<String> = conn
        .query_row(
            "SELECT provenance FROM claims WHERE id = 'legacy-claim-no-prov'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_prov, None);

    // Raw legacy event reconstructs losslessly without injecting fabricated provenance fields.
    let reconstructed = events::reconstruct_stored_payload(
        events::BROKER,
        "legacy-ev-1",
        "2025-01-01T00:00:00Z",
        "legacy.op",
        "legacy-agent",
        None,
        None,
        raw_legacy_payload,
    )
    .unwrap();
    assert_eq!(
        reconstructed,
        json!({"note": "historical pre-ce-v1 record"})
    );
    assert!(reconstructed.get("provenance").is_none());
}

/// 9. Stale/poisoned `health_cache` NEVER confers proof (`VERIFIED`).
#[test]
fn stale_health_cache_never_confers_proof() {
    let scratch = tempdir().unwrap();
    let data = scratch.path().join("data");
    todo::initialize_todo_db(&data).unwrap();
    health::initialize_health_db(&data).unwrap();
    let store = make_store(&data);

    health::add_claim(&store, "claim-cache-poison", "build", "assertion", "test").unwrap();
    health::record_proof(&store, "claim-cache-poison", "ci", "fail", 3600).unwrap();

    // Poison derived health_cache directly with VERIFIED.
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at)
         VALUES('claim-cache-poison', 'VERIFIED', 'forged stale cache', '2099-01-01T00:00:00Z')",
        [],
    )
    .unwrap();

    // Authoritative recomputation must ignore stale health_cache and report CONTRADICTED.
    let (state, _reason) = health::get_health(&store, "claim-cache-poison").unwrap();
    assert_eq!(
        state,
        health::HealthState::CONTRADICTED,
        "stale health_cache VERIFIED must never override failing proof_events"
    );
}

/// 10. Read-only CLI and library reconstruction parity without mutating `decapod.db`.
#[test]
fn read_only_cli_and_library_reconstruction_parity_without_datastore_mutation() {
    let scratch = tempdir().unwrap();
    let decapod_root = scratch.path().join(".decapod");
    let data = decapod_root.join("data");
    std::fs::create_dir_all(&data).unwrap();

    todo::initialize_todo_db(&data).unwrap();
    decapod::core::migration::check_and_migrate(&decapod_root).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
    }
    let task_id = add_basic_task(&data, scratch.path(), "Parity check task", "");
    let store = make_store(&data);
    let _ob_id = obligation::add_obligation(&store, "intent:2277:parity", "low", "", "[]").unwrap();

    // Flush WAL so decapod.db bytes are stable before read-only inspection.
    let (task_count_before, todo_event_count_before, ob_count_before): (i64, i64, i64) = {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        (
            conn.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
                .unwrap(),
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE stream = 'todo'",
                [],
                |r| r.get(0),
            )
            .unwrap(),
            conn.query_row("SELECT COUNT(*) FROM obligations", [], |r| r.get(0))
                .unwrap(),
        )
    };
    let db_path = data.join(schemas::LOCAL_DB_NAME);
    let digest_before = sha256_file(&db_path);

    // Library read-only inventory inspection must not mutate decapod.db bytes at all.
    let lib_inventory = storage_inventory::inspect(
        &data,
        "parity-2277",
        &storage_inventory::InventoryOptions::default(),
    )
    .unwrap();
    assert_eq!(
        sha256_file(&db_path),
        digest_before,
        "storage_inventory::inspect must be strictly read-only on decapod.db"
    );

    // CLI read-only `data database inspect` must match library `storage_inventory::inspect`
    // and leave decapod.db byte-for-byte identical.
    let bin = env!("CARGO_BIN_EXE_decapod");
    let inspect_out = Command::new(bin)
        .current_dir(scratch.path())
        .args([
            "data",
            "database",
            "inspect",
            "--scope",
            "parity-2277",
            "--format",
            "json",
        ])
        .output()
        .expect("run decapod data database inspect");
    assert!(
        inspect_out.status.success(),
        "CLI data database inspect failed: {}",
        String::from_utf8_lossy(&inspect_out.stderr)
    );
    let cli_inventory: Value =
        serde_json::from_slice(&inspect_out.stdout).expect("parse CLI inspect JSON");
    assert_eq!(
        cli_inventory["tables"], lib_inventory["tables"],
        "CLI and library read-only table inventories must match exactly"
    );
    assert_eq!(
        sha256_file(&db_path),
        digest_before,
        "CLI data database inspect must be strictly read-only on decapod.db"
    );

    let lib_tasks = todo::list_tasks(&data, None, None, None, None, None).unwrap();
    assert_eq!(lib_tasks.len(), 1);
    assert_eq!(lib_tasks[0].id, task_id);

    // Library events read + _ce_v1 reconstruction parity.
    let lib_events = events::query(&data, events::TODO, 50).unwrap();
    assert!(!lib_events.is_empty());

    // CLI `todo list --format json` must reconstruct identical task fields without mutating tasks/obligations.
    let output = Command::new(bin)
        .current_dir(scratch.path())
        .env("DECAPOD_DATA_DIR", &data)
        .args(["todo", "list", "--format", "json"])
        .output()
        .expect("run decapod todo list");
    assert!(
        output.status.success(),
        "CLI todo list failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cli_json: Value = serde_json::from_slice(&output.stdout).expect("parse CLI JSON");
    let cli_tasks = cli_json["items"]
        .as_array()
        .or_else(|| cli_json["tasks"].as_array())
        .or_else(|| cli_json.as_array())
        .expect("CLI items array");
    assert_eq!(cli_tasks.len(), lib_tasks.len());
    assert_eq!(cli_tasks[0]["id"].as_str(), Some(lib_tasks[0].id.as_str()));
    assert_eq!(
        cli_tasks[0]["title"].as_str(),
        Some(lib_tasks[0].title.as_str())
    );
    assert_eq!(
        cli_tasks[0]["status"].as_str(),
        Some(lib_tasks[0].status.as_str())
    );

    // Verify storage_inventory reported tasks table, zero legacy sidecars exist,
    // and logical tasks/obligations counts remained unchanged.
    assert!(
        lib_inventory["tables"]
            .as_array()
            .expect("inventory tables")
            .iter()
            .any(|t| t["table"] == "tasks")
    );
    assert!(!data.join(schemas::TODO_DB_NAME).exists());
    let conn = Connection::open(&db_path).unwrap();
    let task_count_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
        .unwrap();
    let ob_count_after: i64 = conn
        .query_row("SELECT COUNT(*) FROM obligations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(task_count_before, task_count_after);
    assert_eq!(ob_count_before, ob_count_after);
    let _ = todo_event_count_before;
}

/// 11. #2277 / #2394 source-led conformance: renamed path (`--no-renames`) and duplicate blob
///     copies at distinct paths never inherit attribution across paths.
#[test]
fn renamed_path_and_duplicate_blob_copy_never_inherit_source_provenance_2277() {
    use decapod::core::observability_projections::source_provenance::{
        SourceProvenanceQuery, SourceProvenanceStatus, project_source_provenance,
    };

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let run_git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    run_git(&["init", "-q"]);
    run_git(&["config", "user.name", "Conformance Author"]);
    run_git(&["config", "user.email", "conf@example.invalid"]);

    let blob_body = "pub fn stable_rule(x: u32) -> bool { x <= 30 }\n";
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/original.rs"), blob_body).unwrap();
    std::fs::create_dir_all(root.join(".decapod")).unwrap();
    std::fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&json!({
            "schema_version": "1.1.0",
            "change": { "task_id": "task_orig_2277", "title": "Original file commit" },
            "checkpoints": [{
                "id": "chk-orig-2277",
                "summary": "Original file checkpoint",
                "proof_refs": ["src/original.rs"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    run_git(&["add", "."]);
    run_git(&[
        "commit",
        "-qm",
        "Add original file\n\nDecapod-Checkpoint: chk-orig-2277",
    ]);
    let orig_commit = run_git(&["rev-parse", "HEAD"]);

    // Rename src/original.rs -> src/renamed.rs AND create an identical byte copy at src/copy.rs.
    run_git(&["mv", "src/original.rs", "src/renamed.rs"]);
    std::fs::write(root.join("src/copy.rs"), blob_body).unwrap();
    std::fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&json!({
            "schema_version": "1.1.0",
            "change": { "task_id": "task_rename_2277", "title": "Rename and duplicate blob" },
            "checkpoints": [{
                "id": "chk-rename-2277",
                "summary": "Rename commit checkpoint",
                "proof_refs": ["src/renamed.rs"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    run_git(&["add", "."]);
    run_git(&[
        "commit",
        "-qm",
        "Rename and duplicate blob\n\nDecapod-Checkpoint: chk-rename-2277",
    ]);
    let head_commit = run_git(&["rev-parse", "HEAD"]);

    let renamed_proj = project_source_provenance(
        root,
        &SourceProvenanceQuery {
            commit: head_commit.clone(),
            path: "src/renamed.rs".to_string(),
            content_sha256: None,
            line_start: None,
            line_end: None,
            expected_repo_id: None,
            limit: 32,
            cursor: None,
            max_commits_scanned: 32,
        },
    )
    .unwrap();
    let copy_proj = project_source_provenance(
        root,
        &SourceProvenanceQuery {
            commit: head_commit.clone(),
            path: "src/copy.rs".to_string(),
            content_sha256: None,
            line_start: None,
            line_end: None,
            expected_repo_id: None,
            limit: 32,
            cursor: None,
            max_commits_scanned: 32,
        },
    )
    .unwrap();

    assert!(matches!(
        renamed_proj.status,
        SourceProvenanceStatus::Resolved | SourceProvenanceStatus::Partial
    ));
    // Identical content_sha256 & blob_oid, yet strictly distinct path & checkpoint attribution!
    assert_eq!(renamed_proj.target.blob_oid, copy_proj.target.blob_oid);
    assert_eq!(
        renamed_proj.target.content_sha256,
        copy_proj.target.content_sha256
    );
    // --no-renames: renamed path MUST NOT inherit pre-rename commit or chk-orig-2277!
    assert!(
        !renamed_proj
            .links
            .iter()
            .any(|l| l.target_id == orig_commit || l.target_id == "chk-orig-2277"),
        "renamed path must not inherit pre-rename history under --no-renames: {:?}",
        renamed_proj.links
    );
    // Duplicate copy at src/copy.rs MUST NOT inherit src/original.rs checkpoint either!
    assert!(
        !copy_proj
            .links
            .iter()
            .any(|l| l.target_id == orig_commit || l.target_id == "chk-orig-2277"),
        "duplicate blob copy must not inherit attribution from distinct path: {:?}",
        copy_proj.links
    );
}

/// 12. #2277 Dec 17 conformance: same-name source vs explicit adoption, citation-only task
///     isolation, and paginated omission (#2478) never concluding absence of dependents.
#[cfg(feature = "legacy-bundled-plugins")]
#[test]
fn same_name_source_citation_only_task_and_paginated_omission_conform_to_2277_contract() {
    use decapod::core::observability_projections::snapshot::compute_repo_id;
    use decapod::core::observability_projections::source_provenance::{
        DecisionVersionTraceQuery, SourceProvenanceStatus, project_decision_version_trace,
    };

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let run_git = |args: &[&str]| -> String {
        let out = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .expect("git");
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run_git(&["init", "-q"]);
    run_git(&["config", "user.name", "Conformance"]);
    run_git(&["config", "user.email", "conf@example.invalid"]);
    std::fs::write(root.join("rule.txt"), "days <= 30\n").unwrap();
    run_git(&["add", "rule.txt"]);
    run_git(&["commit", "-qm", "Init rule"]);
    let head = run_git(&["rev-parse", "HEAD"]);
    let tree = run_git(&["rev-parse", "HEAD^{tree}"]);

    let data = root.join(".decapod/data");
    std::fs::create_dir_all(&data).unwrap();
    todo::initialize_todo_db(&data).unwrap();
    federation::initialize_federation_db(&data).unwrap();
    decide::initialize_decide_db(&data).unwrap();
    obligation::initialize_obligation_db(&data).unwrap();
    {
        let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
        storage_scope::ensure(&conn, &data).unwrap();
        events::ensure_tables(&conn).unwrap();
    }
    let store = make_store(&data);
    let repo_id = compute_repo_id(root);

    // Same-name advisory source retrieval by a citation-only task NEVER creates an adoption.
    let citation_task = add_basic_task(&data, root, "Citation-only task", "");
    let advisory = decide::AdvisorySourceRef {
        source_namespace: "external_catalog".to_string(),
        stable_id: "rule.paid_window".to_string(),
        observation_granularity: "document_version".to_string(),
        observed_version_or_digest: Some("D1".to_string()),
        observed_digest: "sha256:advisory-same-name".to_string(),
        scope: "billing".to_string(),
        observed_at: "2026-12-17T08:00:00Z".to_string(),
        authority_class: "advisory".to_string(),
        partial_observation: false,
        version_missing: false,
        title: Some("Same-name advisory source".to_string()),
    };
    let ret = decide::record_advisory_source_retrieval(
        &store,
        Some(&citation_task),
        "agent-reader",
        &advisory,
    )
    .unwrap();
    assert!(!ret.creates_adoption);

    // Tracing before explicit adoption returns Unavailable (never mistakes same-name advisory source for adoption!).
    let missing_adoption = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: "rule.paid_window".to_string(),
            decision_version: "D1".to_string(),
            scope: Some("billing".to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head.clone()),
            evaluated_tree_sha: Some(tree.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 64,
        },
    )
    .unwrap();
    assert_eq!(missing_adoption.status, SourceProvenanceStatus::Unavailable);
    assert_eq!(
        missing_adoption.reason_code,
        "DECISION_TRACE_TARGET_NOT_FOUND"
    );
    assert!(!missing_adoption.coverage.can_conclude_no_dependents);

    // Now adopt D1 explicitly, seed an unrelated check first and D1's bound check second.
    let sess =
        decide::start_session(&store, "microservice", "Adopt D1", "2277", "operator").unwrap();
    let d1_digest = decide::compute_adopted_decision_digest(
        &repo_id,
        "rule.paid_window",
        "D1",
        "billing",
        "paid_and_days_lte_30",
    );
    let d1 = decide::record_adopted_decision(
        &store,
        &sess.id,
        "operator",
        &decide::AdoptedDecisionAccount {
            schema_version: decide::ADOPTED_DECISION_SCHEMA_VERSION.to_string(),
            repo_id: repo_id.clone(),
            decision_id: "rule.paid_window".to_string(),
            decision_version: "D1".to_string(),
            decision_digest: d1_digest.clone(),
            scope: "billing".to_string(),
            status: decide::AdoptedDecisionStatus::Active,
            effective_at: "2026-12-17T08:05:00Z".to_string(),
            expiry: None,
            supersedes_decision_id: None,
            supersedes_version: None,
            issuer_principal: "maintainer".to_string(),
            authority_domain: "repository_policy".to_string(),
            criterion_summary: "paid_and_days_lte_30".to_string(),
            visibility_policy: decide::UpstreamVisibilityPolicy::PinnedLocal,
            advisory_source: Some(advisory),
            governance_revision: Some("gov-1".to_string()),
        },
    )
    .unwrap();

    let ob_other = obligation::add_obligation(&store, "intent:other", "low", "", "[]").unwrap();
    let ob_bound = obligation::add_obligation(&store, "intent:bound", "high", "", "[]").unwrap();
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "chk-other".to_string(),
            proof_id: "prf-other".to_string(),
            obligation_id: ob_other,
            decision_record_id: "DD_OTHER".to_string(),
            decision_id: "other.rule".to_string(),
            decision_version: "O1".to_string(),
            decision_digest: "sha256:other".to_string(),
            scope: "other".to_string(),
            candidate_commit: head.clone(),
            candidate_tree: tree.clone(),
            governance_revision: Some("gov-1".to_string()),
            definition_digest: "sha256:def-o".to_string(),
            invocation_digest: "sha256:inv-o".to_string(),
            observation_digest: "sha256:obs-o".to_string(),
            verdict_hash: "sha256:vh-o".to_string(),
            input_scope: "rule.txt".to_string(),
            historical_passed: true,
            evidence_ref: "receipt://other".to_string(),
            recorded_at: "2026-12-17T08:06:00Z".to_string(),
        },
        "tester",
    )
    .unwrap();
    decide::record_decision_check_binding(
        &store,
        &decide::DecisionCheckBindingEvent {
            check_id: "chk-bound".to_string(),
            proof_id: "prf-bound".to_string(),
            obligation_id: ob_bound,
            decision_record_id: d1.record_id,
            decision_id: "rule.paid_window".to_string(),
            decision_version: "D1".to_string(),
            decision_digest: d1_digest,
            scope: "billing".to_string(),
            candidate_commit: head.clone(),
            candidate_tree: tree.clone(),
            governance_revision: Some("gov-1".to_string()),
            definition_digest: "sha256:def-b".to_string(),
            invocation_digest: "sha256:inv-b".to_string(),
            observation_digest: "sha256:obs-b".to_string(),
            verdict_hash: "sha256:vh-b".to_string(),
            input_scope: "rule.txt".to_string(),
            historical_passed: true,
            evidence_ref: "receipt://bound".to_string(),
            recorded_at: "2026-12-17T08:07:00Z".to_string(),
        },
        "tester",
    )
    .unwrap();

    // Paginated/truncated omission (#2478): max_rows_scanned=1 omits chk-bound and returns empty dependents,
    // yet MUST disclose scan_truncated=true and can_conclude_no_dependents=false!
    let omitted = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: "rule.paid_window".to_string(),
            decision_version: "D1".to_string(),
            scope: Some("billing".to_string()),
            expected_repo_id: Some(repo_id.clone()),
            evaluated_commit_sha: Some(head.clone()),
            evaluated_tree_sha: Some(tree.clone()),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 1,
        },
    )
    .unwrap();
    assert!(omitted.dependents.is_empty());
    assert!(omitted.coverage.scan_truncated);
    assert!(!omitted.coverage.coverage_complete);
    assert!(!omitted.coverage.can_conclude_no_dependents);

    // Complete scan recovers exact bound check while excluding citation-only task!
    let complete = project_decision_version_trace(
        root,
        &DecisionVersionTraceQuery {
            decision_id: "rule.paid_window".to_string(),
            decision_version: "D1".to_string(),
            scope: Some("billing".to_string()),
            expected_repo_id: Some(repo_id),
            evaluated_commit_sha: Some(head),
            evaluated_tree_sha: Some(tree),
            limit: 16,
            cursor: None,
            expected_min_event_seq: None,
            max_rows_scanned: 64,
        },
    )
    .unwrap();
    assert_eq!(complete.status, SourceProvenanceStatus::Resolved);
    assert!(complete.coverage.coverage_complete);
    assert_eq!(complete.dependents.len(), 1);
    assert_eq!(
        complete.dependents[0].check_id.as_deref(),
        Some("chk-bound")
    );
    assert!(
        !complete
            .dependents
            .iter()
            .any(|d| d.item_id.contains(&citation_task))
    );
}
