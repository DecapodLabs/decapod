//! Regression & qualification suite for `DecapodLabs/decapod#2778`:
//! - Exact-ID peer request verification independent of discovery pages/filters
//! - Bounded cursor-paginated discovery (cap remains 256, never raised)
//! - 255 / 256 / 257 / 513 distinct IDs across all-open & earlier-withdrawn histories
//!   with both distinct and tied epochs, plus absent/withdrawn/superseded checks
//! - Independent fold comparison against raw `events` table
//! - Bounded O(1) read cost for exact-ID verification as history grows
//! - Stable snapshot pagination across mid-pagination inserts/withdrawals, restart,
//!   wrong-scope cursors, tampered cursors, and read-only non-mutation guarantees
//! - Real CLI RPC (`peer.request.list`, `peer.request.verify`) regression

use decapod::core::broker::DbBroker;
use decapod::core::events::{self, append_on_conn};
use decapod::core::peer_collaboration::{
    AcceptanceEvidenceSpec, PEER_REQUEST_MAX_PAGE_LIMIT, PEER_REQUEST_PROPOSE_EVENT_TYPE,
    PEER_REQUEST_WITHDRAW_EVENT_TYPE, PeerProposalNonAuthorityInvariants, PeerPublicationRights,
    PeerRequestStatus, ProposePeerRequestInput, list_open_peer_requests, list_peer_requests,
    list_peer_requests_page, lookup_peer_request_by_id, propose_scoped_peer_request,
    verify_peer_request_active_for_claim, withdraw_scoped_peer_request,
};
use decapod::core::principal_authz::DelegationChain;
use decapod::core::todo::{initialize_todo_db, todo_db_path};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.is_file() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.is_file() {
            return path;
        }
    }
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

fn scrub_env(cmd: &mut Command, home: &Path, xdg: [&Path; 4]) {
    let keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("XDG_")
        })
        .collect();
    for key in keys {
        cmd.env_remove(key);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg[0])
        .env("XDG_DATA_HOME", xdg[1])
        .env("XDG_STATE_HOME", xdg[2])
        .env("XDG_CACHE_HOME", xdg[3]);
}

fn make_delegation_chain(actor: &str, task_id: &str) -> DelegationChain {
    DelegationChain {
        delegated_by_human_principal: "human:alex".to_string(),
        acting_agent_principal: actor.to_string(),
        task_id: task_id.to_string(),
        commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
        delegator_revocation_epoch: 1,
        delegated_scopes: BTreeSet::from(["path:src/".to_string()]),
    }
}

fn make_input(request_id: &str, epoch: u64, actor: &str) -> ProposePeerRequestInput {
    ProposePeerRequestInput {
        request_id: Some(request_id.to_string()),
        task_id: Some("task_2778".to_string()),
        originating_intent_ref: "intent:change_2778".to_string(),
        originating_principal: "human:alex".to_string(),
        delegation_chain: make_delegation_chain(actor, "task_2778"),
        scope: "path:src/".to_string(),
        proposer_actor: actor.to_string(),
        epoch,
        summary: format!("Check candidate for {request_id}"),
        acceptance_evidence: vec![AcceptanceEvidenceSpec {
            check_id: "chk_exact".to_string(),
            description: "Exact candidate verification".to_string(),
            required_artifact_kind: "cargo_test".to_string(),
            exact_commit_bound: true,
        }],
        stopping_criteria: vec!["exact candidate check passes".to_string()],
        publication_rights: PeerPublicationRights::default(),
        invariants: PeerProposalNonAuthorityInvariants::default(),
    }
}

/// Independent fold directly over raw `events` table rows in SQLite.
fn independent_event_fold(store_root: &Path) -> BTreeMap<String, (u64, PeerRequestStatus)> {
    let db_path = todo_db_path(store_root);
    let conn = decapod::core::db::Connection::open(&db_path).expect("open db");
    let mut stmt = conn
        .prepare(
            "SELECT event_type, payload
             FROM events
             WHERE stream = 'todo'
               AND event_type IN ('peer.request.propose', 'peer.request.withdraw')
             ORDER BY seq ASC, event_id ASC",
        )
        .expect("prepare independent fold");
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .expect("query independent fold");
    let mut folded: BTreeMap<String, (u64, PeerRequestStatus)> = BTreeMap::new();
    for row in rows {
        let (event_type, payload_str) = row.expect("row");
        let val: Value = serde_json::from_str(&payload_str).expect("json");
        let inner = val.get("payload").unwrap_or(&val);
        if event_type == PEER_REQUEST_PROPOSE_EVENT_TYPE {
            let id = inner["request_id"]
                .as_str()
                .expect("request_id")
                .to_string();
            let epoch = inner["epoch"].as_u64().expect("epoch");
            folded.insert(id, (epoch, PeerRequestStatus::Open));
        } else if event_type == PEER_REQUEST_WITHDRAW_EVENT_TYPE {
            let id = inner["request_id"].as_str().expect("request_id");
            let status_str = inner["status"].as_str().unwrap_or("withdrawn");
            let status = match status_str {
                "superseded" => PeerRequestStatus::Superseded,
                _ => PeerRequestStatus::Withdrawn,
            };
            if let Some(entry) = folded.get_mut(id) {
                entry.1 = status;
            }
        }
    }
    folded
}

fn event_table_stats(store_root: &Path) -> (i64, i64) {
    let db_path = todo_db_path(store_root);
    let conn = decapod::core::db::Connection::open(&db_path).expect("open db");
    conn.query_row(
        "SELECT COUNT(*), COALESCE(MAX(seq), 0) FROM events WHERE stream = 'todo'",
        [],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )
    .expect("event stats")
}

/// Seed `total` requests directly via `DbBroker::with_transaction` in one fast transaction
/// so 513-request matrix tests complete in milliseconds while writing canonical `events::TODO` rows.
fn seed_peer_requests_bulk(
    store_root: &Path,
    total: usize,
    tied_epoch: bool,
    withdraw_prior: bool,
) -> (String, Vec<String>) {
    initialize_todo_db(store_root).expect("init todo db");
    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    let actor = "agent-alpha";
    let mut ids = Vec::with_capacity(total);

    broker
        .with_transaction(&db_path, actor, None, "test.seed_peer_requests", |conn| {
            for i in (1..=total).rev() {
                let req_id = format!("r{i:04}");
                let epoch = if tied_epoch { 1 } else { i as u64 };
                let record = serde_json::json!({
                    "schema_version": "decapod.peer-collaboration.v1",
                    "request_id": req_id,
                    "task_id": "task_2778",
                    "originating_intent_ref": "intent:change_2778",
                    "originating_principal": "human:alex",
                    "delegation_chain": make_delegation_chain(actor, "task_2778"),
                    "scope": "path:src/",
                    "proposer_actor": actor,
                    "epoch": epoch,
                    "summary": format!("Peer check for {req_id}"),
                    "acceptance_evidence": [{
                        "check_id": "chk_exact",
                        "description": "Exact candidate verification",
                        "required_artifact_kind": "cargo_test",
                        "exact_commit_bound": true
                    }],
                    "stopping_criteria": ["exact candidate check passes"],
                    "publication_rights": {
                        "can_publish": false,
                        "requires_exact_candidate_validation": true,
                        "requires_guarded_publication_path": true,
                        "allowed_target_branch": "master"
                    },
                    "status": "open",
                    "invariants": {
                        "creates_custody": false,
                        "rewrites_intent": false,
                        "grants_authority": false,
                        "satisfies_check": false,
                        "widens_scope": false
                    },
                    "created_at": "1798330000Z"
                });
                let propose_ev = serde_json::json!({
                    "ts": "1798330000Z",
                    "event_id": format!("ev_prop_{req_id}"),
                    "event_type": PEER_REQUEST_PROPOSE_EVENT_TYPE,
                    "status": "success",
                    "task_id": "task_2778",
                    "actor": actor,
                    "payload": record,
                });
                append_on_conn(conn, events::TODO, &propose_ev)?;

                if withdraw_prior && i < total {
                    let withdraw_ev = serde_json::json!({
                        "ts": "1798330001Z",
                        "event_id": format!("ev_wdr_{req_id}"),
                        "event_type": PEER_REQUEST_WITHDRAW_EVENT_TYPE,
                        "status": "success",
                        "task_id": "task_2778",
                        "actor": actor,
                        "payload": {
                            "request_id": req_id,
                            "task_id": "task_2778",
                            "withdrawn_by": actor,
                            "epoch": epoch,
                            "reason": "superseded_by_later_candidate",
                            "status": "withdrawn"
                        },
                    });
                    append_on_conn(conn, events::TODO, &withdraw_ev)?;
                }
                ids.push(req_id);
            }
            Ok(())
        })
        .expect("bulk seed peer requests");

    let target = format!("r{total:04}");
    (target, ids)
}

#[test]
fn peer_request_verification_and_pagination_matrix_255_256_257_513() {
    for total in [255usize, 256, 257, 513] {
        for tied_epoch in [false, true] {
            for withdraw_prior in [true, false] {
                let tmp = TempDir::new().expect("tempdir");
                let store_root = tmp.path();
                let (target_id, _) =
                    seed_peer_requests_bulk(store_root, total, tied_epoch, withdraw_prior);

                let stats_before = event_table_stats(store_root);

                // 1. Exact-ID verification MUST succeed regardless of page/filter or history size.
                let check = verify_peer_request_active_for_claim(
                    store_root,
                    &target_id,
                    "agent-beta",
                    "human:jordan",
                    "path:src/",
                )
                .unwrap_or_else(|e| {
                    panic!(
                        "verify failed for total={total}, tied={tied_epoch}, withdraw_prior={withdraw_prior}: {e}"
                    )
                });
                assert_eq!(check.request_id, target_id);
                assert_eq!(check.status, PeerRequestStatus::Open);
                assert!(!check.proposal_grants_authority);
                assert!(!check.proposal_creates_custody);
                assert!(!check.proposal_rewrites_intent);
                assert!(!check.proposal_satisfies_check);

                // 2. Bounded read cost: exact lookup deserializes O(1) events even at 513 requests.
                let (found, metrics) =
                    lookup_peer_request_by_id(store_root, &target_id).expect("exact lookup");
                assert!(found.is_some());
                assert!(
                    metrics.events_deserialized <= 2,
                    "expected O(1) exact-ID read cost, got {} events deserialized for total={total}",
                    metrics.events_deserialized
                );
                assert_eq!(metrics.sql_chunks, 1);

                // 3. Truly absent ID fails closed with NotFound and deserializes 0 events.
                let absent_err = verify_peer_request_active_for_claim(
                    store_root,
                    "r_does_not_exist",
                    "agent-beta",
                    "human:jordan",
                    "path:src/",
                )
                .expect_err("absent ID must fail");
                assert!(
                    absent_err.to_string().contains("not found"),
                    "unexpected absent error: {absent_err}"
                );
                let (absent_opt, absent_metrics) =
                    lookup_peer_request_by_id(store_root, "r_does_not_exist")
                        .expect("absent lookup");
                assert!(absent_opt.is_none());
                assert_eq!(absent_metrics.events_deserialized, 0);

                // 4. Withdrawn earlier ID fails closed with PEER_REQUEST_WITHDRAWN.
                if withdraw_prior {
                    let withdrawn_err = verify_peer_request_active_for_claim(
                        store_root,
                        "r0001",
                        "agent-beta",
                        "human:jordan",
                        "path:src/",
                    )
                    .expect_err("withdrawn ID must fail closed");
                    assert!(
                        withdrawn_err.to_string().contains("PEER_REQUEST_WITHDRAWN"),
                        "unexpected withdrawn error: {withdrawn_err}"
                    );
                }

                // 5. Paginate open-only and unfiltered views with cap=256 (even requesting 1000)
                //    and compare against independent fold of raw events.
                let independent = independent_event_fold(store_root);
                for open_only in [true, false] {
                    let mut collected = Vec::new();
                    let mut cursor: Option<String> = None;
                    let mut pages = 0usize;
                    loop {
                        let page = list_peer_requests_page(
                            store_root,
                            open_only,
                            1000, // cap MUST stay bounded at 256
                            cursor.as_deref(),
                        )
                        .expect("list page");
                        pages += 1;
                        assert_eq!(page.limit, PEER_REQUEST_MAX_PAGE_LIMIT);
                        assert!(page.requests.len() <= PEER_REQUEST_MAX_PAGE_LIMIT);
                        assert_eq!(page.has_more, page.incomplete_coverage);
                        assert!(!page.grants_authority);
                        assert!(!page.creates_custody);
                        if page.has_more {
                            assert!(page.next_cursor.is_some());
                        } else {
                            assert!(page.next_cursor.is_none());
                        }
                        collected.extend(page.requests);
                        if let Some(next) = page.next_cursor {
                            cursor = Some(next);
                        } else {
                            break;
                        }
                        assert!(pages <= 10, "pagination loop runaway");
                    }

                    let mut expected: Vec<(u64, String)> = independent
                        .iter()
                        .filter(|(_, (_, st))| !open_only || *st == PeerRequestStatus::Open)
                        .map(|(id, (ep, _))| (*ep, id.clone()))
                        .collect();
                    expected.sort();

                    let actual: Vec<(u64, String)> = collected
                        .iter()
                        .map(|r| (r.epoch, r.request_id.clone()))
                        .collect();
                    assert_eq!(
                        actual, expected,
                        "paginated view diverged from independent fold (total={total}, tied={tied_epoch}, withdraw_prior={withdraw_prior}, open_only={open_only})"
                    );
                }

                // 6. Legacy helpers preserve existing bounded behavior (<= 256).
                let legacy_open = list_open_peer_requests(store_root, 256).expect("legacy open");
                assert!(legacy_open.len() <= PEER_REQUEST_MAX_PAGE_LIMIT);
                if withdraw_prior {
                    assert_eq!(legacy_open.len(), 1);
                    assert_eq!(legacy_open[0].request_id, target_id);
                }
                let legacy_all = list_peer_requests(store_root, false, 256).expect("legacy all");
                assert!(legacy_all.len() <= PEER_REQUEST_MAX_PAGE_LIMIT);

                // 7. Read-only guarantee: zero mutations to events table from inspection.
                let stats_after = event_table_stats(store_root);
                assert_eq!(
                    stats_before, stats_after,
                    "inspection must never mutate events table"
                );
            }
        }
    }
}

#[test]
fn peer_request_pagination_stability_mutations_restart_and_wrong_scope_cursors() {
    let tmp_a = TempDir::new().expect("tempdir A");
    let tmp_b = TempDir::new().expect("tempdir B");
    let store_a = tmp_a.path();
    let store_b = tmp_b.path();

    // Seed 300 open requests with tied epoch = 7 in store A, and 10 in store B.
    let (_target_a, _) = seed_peer_requests_bulk(store_a, 300, true, false);
    let (_target_b, _) = seed_peer_requests_bulk(store_b, 10, true, false);

    // Page 1 of store A (limit 100 -> 100 items, has_more = true).
    let page1 = list_peer_requests_page(store_a, true, 100, None).expect("page 1");
    assert_eq!(page1.requests.len(), 100);
    assert!(page1.has_more);
    assert!(page1.incomplete_coverage);
    assert!(!page1.snapshot_stale);
    let cursor1 = page1.next_cursor.clone().expect("cursor 1");

    // Mutate store A between reads:
    // - Insert a new request r0000 (sorts BEFORE page 1!)
    // - Withdraw r0150 (which falls inside page 2!)
    propose_scoped_peer_request(
        store_a,
        "agent-alpha",
        make_input("r0000", 1, "agent-alpha"),
    )
    .expect("insert r0000 between reads");
    withdraw_scoped_peer_request(store_a, "agent-alpha", "r0150", 2, "withdrawn mid-scan")
        .expect("withdraw r0150 between reads");

    // Reopen path freshly (simulating process restart) and read page 2 & page 3 with cursor1.
    let reopened_store_a = PathBuf::from(store_a);
    let page2 =
        list_peer_requests_page(&reopened_store_a, true, 100, Some(&cursor1)).expect("page 2");
    assert_eq!(page2.requests.len(), 100);
    assert!(page2.has_more);
    assert!(
        page2.snapshot_stale,
        "page 2 must report snapshot_stale=true after mid-scan mutations"
    );
    assert_eq!(page2.snapshot_seq, page1.snapshot_seq);
    assert!(page2.latest_seq > page2.snapshot_seq);
    let cursor2 = page2.next_cursor.clone().expect("cursor 2");

    let page3 =
        list_peer_requests_page(&reopened_store_a, true, 100, Some(&cursor2)).expect("page 3");
    assert_eq!(page3.requests.len(), 100);
    assert!(!page3.has_more);
    assert!(page3.next_cursor.is_none());

    // Combined snapshot view has all 300 original items, zero duplicates, zero skips.
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for item in page1
        .requests
        .iter()
        .chain(page2.requests.iter())
        .chain(page3.requests.iter())
    {
        assert!(
            seen.insert(item.request_id.clone()),
            "duplicate item across pages: {}",
            item.request_id
        );
    }
    assert_eq!(seen.len(), 300);
    assert!(
        !seen.contains("r0000"),
        "new post-snapshot insert must not shift pinned snapshot"
    );
    assert!(
        seen.contains("r0150"),
        "pinned snapshot still exposes r0150 from snapshot_seq"
    );

    // Recheck before acting: r0150 was withdrawn after snapshot_seq -> MUST fail closed!
    let r0150_err = verify_peer_request_active_for_claim(
        &reopened_store_a,
        "r0150",
        "agent-beta",
        "human:jordan",
        "path:src/",
    )
    .expect_err("r0150 withdrawn after snapshot must fail closed on verify");
    assert!(r0150_err.to_string().contains("PEER_REQUEST_WITHDRAWN"));

    // Wrong-scope cursor: open_only=true cursor used on open_only=false MUST fail closed.
    let filter_mismatch = list_peer_requests_page(store_a, false, 100, Some(&cursor1))
        .expect_err("open_only mismatch must fail closed");
    assert!(
        filter_mismatch
            .to_string()
            .contains("PEER_REQUEST_CURSOR_SCOPE_MISMATCH"),
        "unexpected error: {filter_mismatch}"
    );

    // Wrong-scope cursor: store A cursor used on store B MUST fail closed.
    let store_mismatch = list_peer_requests_page(store_b, true, 100, Some(&cursor1))
        .expect_err("cross-store cursor must fail closed");
    assert!(
        store_mismatch
            .to_string()
            .contains("PEER_REQUEST_CURSOR_SCOPE_MISMATCH"),
        "unexpected error: {store_mismatch}"
    );

    // Tampered / invalid cursor MUST fail closed.
    let mut tampered = cursor1.clone();
    tampered.push_str("00");
    let tampered_err = list_peer_requests_page(store_a, true, 100, Some(&tampered))
        .expect_err("tampered cursor must fail closed");
    assert!(
        tampered_err
            .to_string()
            .contains("PEER_REQUEST_CURSOR_INVALID"),
        "unexpected error: {tampered_err}"
    );
    let malformed_err = list_peer_requests_page(store_a, true, 100, Some("not-a-cursor"))
        .expect_err("malformed cursor must fail closed");
    assert!(
        malformed_err
            .to_string()
            .contains("PEER_REQUEST_CURSOR_INVALID"),
        "unexpected error: {malformed_err}"
    );
}

#[test]
fn peer_request_superseded_status_fails_closed_on_verify() {
    let tmp = TempDir::new().expect("tempdir");
    let store_root = tmp.path();
    let (target_id, _) = seed_peer_requests_bulk(store_root, 260, false, true);

    // Append a superseded withdrawal event for the 260th request.
    let broker = DbBroker::new(store_root);
    let db_path = todo_db_path(store_root);
    broker
        .with_transaction(&db_path, "agent-alpha", None, "test.supersede", |conn| {
            let ev = serde_json::json!({
                "ts": "1798330005Z",
                "event_id": "ev_superseded_260",
                "event_type": PEER_REQUEST_WITHDRAW_EVENT_TYPE,
                "status": "success",
                "task_id": "task_2778",
                "actor": "agent-alpha",
                "payload": {
                    "request_id": target_id,
                    "task_id": "task_2778",
                    "withdrawn_by": "agent-alpha",
                    "epoch": 261,
                    "reason": "superseded_by_newer_revision",
                    "status": "superseded"
                },
            });
            append_on_conn(conn, events::TODO, &ev)?;
            Ok(())
        })
        .expect("append superseded event");

    let err = verify_peer_request_active_for_claim(
        store_root,
        &target_id,
        "agent-beta",
        "human:jordan",
        "path:src/",
    )
    .expect_err("superseded request must fail closed");
    assert!(
        err.to_string().contains("PEER_REQUEST_SUPERSEDED"),
        "unexpected error: {err}"
    );
}

fn run_decapod(repo: &Path, home: &Path, xdg: [&Path; 4], agent_id: &str, args: &[&str]) -> Output {
    let mut cmd = Command::new(resolve_decapod_bin());
    scrub_env(&mut cmd, home, xdg);
    cmd.current_dir(repo)
        .env("DECAPOD_AGENT_ID", agent_id)
        .env("DECAPOD_SESSION_PASSWORD", "test-pass-2778")
        .args(args);
    cmd.output().expect("run decapod")
}

#[test]
fn peer_request_rpc_list_pagination_and_verify_beyond_256_withdrawn() {
    let tmp = TempDir::new().expect("tempdir");
    let repo = tmp.path().join("repo");
    let home = tmp.path().join("home");
    let xdg_cfg = tmp.path().join("xdg_cfg");
    let xdg_data = tmp.path().join("xdg_data");
    let xdg_state = tmp.path().join("xdg_state");
    let xdg_cache = tmp.path().join("xdg_cache");
    for d in [&repo, &home, &xdg_cfg, &xdg_data, &xdg_state, &xdg_cache] {
        fs::create_dir_all(d).expect("mkdir");
    }
    let xdg = [
        xdg_cfg.as_path(),
        xdg_data.as_path(),
        xdg_state.as_path(),
        xdg_cache.as_path(),
    ];

    // Initialize disposable git + decapod repository.
    let git_init = Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q"])
        .output()
        .expect("git init");
    assert!(git_init.status.success());

    let init_out = run_decapod(&repo, &home, xdg, "agent-rpc-a", &["init", "--force"]);
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let sess_out = run_decapod(&repo, &home, xdg, "agent-rpc-a", &["session", "acquire"]);
    assert!(
        sess_out.status.success(),
        "session acquire failed: {}",
        String::from_utf8_lossy(&sess_out.stderr)
    );

    // Seed 256 withdrawn + 1 open request (total = 257) into the repo's store.
    let store_root = repo.join(".decapod").join("data");
    let (target_id, _) = seed_peer_requests_bulk(&store_root, 257, false, true);
    let stats_before = event_table_stats(&store_root);

    // 1. RPC peer.request.list (open_only=true) discovers r0257.
    let list_open = run_decapod(
        &repo,
        &home,
        xdg,
        "agent-rpc-a",
        &[
            "rpc",
            "--op",
            "peer.request.list",
            "--params",
            r#"{"open_only":true,"limit":256}"#,
        ],
    );
    assert!(
        list_open.status.success(),
        "peer.request.list failed: {}",
        String::from_utf8_lossy(&list_open.stderr)
    );
    let open_json: Value = serde_json::from_slice(&list_open.stdout).expect("parse list json");
    let open_reqs = open_json["result"]["requests"]
        .as_array()
        .expect("requests array");
    assert_eq!(open_reqs.len(), 1);
    assert_eq!(
        open_reqs[0]["request_id"].as_str(),
        Some(target_id.as_str())
    );
    assert_eq!(open_json["result"]["has_more"].as_bool(), Some(false));
    assert_eq!(
        open_json["result"]["incomplete_coverage"].as_bool(),
        Some(false)
    );

    // 2. RPC peer.request.list (open_only=false) returns 256 on page 1 + cursor, 1 on page 2.
    let list_all_p1 = run_decapod(
        &repo,
        &home,
        xdg,
        "agent-rpc-a",
        &[
            "rpc",
            "--op",
            "peer.request.list",
            "--params",
            r#"{"open_only":false,"limit":256}"#,
        ],
    );
    assert!(list_all_p1.status.success());
    let p1_json: Value = serde_json::from_slice(&list_all_p1.stdout).expect("parse p1 json");
    assert_eq!(
        p1_json["result"]["requests"]
            .as_array()
            .expect("p1 array")
            .len(),
        256
    );
    assert_eq!(p1_json["result"]["has_more"].as_bool(), Some(true));
    assert_eq!(
        p1_json["result"]["incomplete_coverage"].as_bool(),
        Some(true)
    );
    let cursor = p1_json["result"]["next_cursor"]
        .as_str()
        .expect("next_cursor")
        .to_string();

    let p2_params = json!({"open_only": false, "limit": 256, "cursor": cursor}).to_string();
    let list_all_p2 = run_decapod(
        &repo,
        &home,
        xdg,
        "agent-rpc-a",
        &["rpc", "--op", "peer.request.list", "--params", &p2_params],
    );
    assert!(list_all_p2.status.success());
    let p2_json: Value = serde_json::from_slice(&list_all_p2.stdout).expect("parse p2 json");
    let p2_reqs = p2_json["result"]["requests"].as_array().expect("p2 array");
    assert_eq!(p2_reqs.len(), 1);
    assert_eq!(p2_reqs[0]["request_id"].as_str(), Some(target_id.as_str()));
    assert_eq!(p2_json["result"]["has_more"].as_bool(), Some(false));

    // 3. RPC peer.request.verify succeeds for r0257 (which was beyond the first 256 unfiltered rows!).
    let verify_params = json!({
        "request_id": target_id,
        "claiming_principal": "human:jordan",
        "claiming_scope": "path:src/"
    })
    .to_string();
    let verify_ok = run_decapod(
        &repo,
        &home,
        xdg,
        "agent-rpc-a",
        &[
            "rpc",
            "--op",
            "peer.request.verify",
            "--params",
            &verify_params,
        ],
    );
    assert!(
        verify_ok.status.success(),
        "peer.request.verify failed: {}",
        String::from_utf8_lossy(&verify_ok.stderr)
    );
    let verify_json: Value = serde_json::from_slice(&verify_ok.stdout).expect("parse verify json");
    assert_eq!(
        verify_json["result"]["request_id"].as_str(),
        Some(target_id.as_str())
    );
    assert_eq!(
        verify_json["result"]["proposal_grants_authority"].as_bool(),
        Some(false)
    );
    assert_eq!(
        verify_json["result"]["proposal_creates_custody"].as_bool(),
        Some(false)
    );

    // 4. RPC peer.request.verify fails closed for withdrawn r0001.
    let verify_wdr = run_decapod(
        &repo,
        &home,
        xdg,
        "agent-rpc-a",
        &[
            "rpc",
            "--op",
            "peer.request.verify",
            "--params",
            r#"{"request_id":"r0001","claiming_principal":"human:jordan","claiming_scope":"path:src/"}"#,
        ],
    );
    assert!(!verify_wdr.status.success());
    let wdr_combined = format!(
        "{}{}",
        String::from_utf8_lossy(&verify_wdr.stdout),
        String::from_utf8_lossy(&verify_wdr.stderr)
    );
    assert!(
        wdr_combined.contains("PEER_REQUEST_WITHDRAWN"),
        "expected PEER_REQUEST_WITHDRAWN, got: {wdr_combined}"
    );

    // 5. Inspection RPCs caused zero mutations to events::TODO.
    let stats_after = event_table_stats(&store_root);
    assert_eq!(stats_before, stats_after);
}
