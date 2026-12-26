//! End-to-end integration proof for `[repo] backend = "darkmatter"` (and accepted alias `"cloud"`)
//! routed 100% through `memoria-core 0.5.0` (`CloudObjectStoreBackend` + `DactylCloudTransport`)
//! -> `dactyl-db 0.30.0` (`CloudConnector::{memoria_commit, memoria_read}`) -> Propodus Migration 136/137.
//!
//! Proves (with ZERO live production mutations):
//! 1. `[repo] backend = "darkmatter"` and alias `"cloud"` (canonical emitted `"darkmatter"`) operate
//!    with ZERO `.git`, ZERO `<repo>.decapod`, ZERO `.decapod/memoria/`, and ZERO `.decapod/data/decapod.db`.
//! 2. Full `todo`, `knowledge` (including 1-RTT `RecordLookupQuery` with strict `AdvisoryMemory` vs
//!    `ControlPlane` isolation), `policy` (single-use receipt CAS), and hash-chained ledger workflows.
//! 3. Live loopback HTTP round-trip through `memoria-core`'s `DactylCloudTransport` -> `dactyl-db`
//!    -> local mock Propodus Migration 136/137 endpoints (`propodus_memoria_write_v1` /
//!    `propodus_memoria_read_v1`), verifying `payload_b64`, 1 MiB archive write batching (`memoria#257`),
//!    and strict cross-repository isolation.
//! 4. Fail-closed negative controls: missing/empty origin URI, credential-bearing URI (`user:pass@host`),
//!    unauthenticated session (`CLOUD_PRINCIPAL_UNVERIFIED`), HTTP 401 session rejection without raw error
//!    leakage, and tampered object SHA-256 rejection.

#![allow(clippy::disallowed_types)]

use decapod::core::broker::DbBroker;
use decapod::core::error::DecapodError;
use decapod::core::memoria_cloud::{
    MEMORIA_OBJECT_STORE_SCHEMA_VERSION, MemoriaCloudDriver, register_in_memory_cloud_for_project,
    unregister_backend_for_project, validate_cloud_origin_uri,
};
use decapod::core::state_backend::{
    PolicyApprovalRecord, PolicyGrantStore, PolicyTransitionReceiptState,
};
use decapod::core::state_runtime;
use decapod::core::store::{Store, StoreKind};
use decapod::core::todo::{self, ClaimMode, TodoCommand};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, SearchOptions,
};
use decapod::plugins::memoria_bridge;
use memoria_core::DatagramPlane;
use memoria_core::storage_backend::{
    LedgerAppendRequest, LedgerReadQuery, MemoriaBackendKind, RecordLookupQuery,
};
use serde_json::json;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn init_non_git_cloud_project(
    parent: &Path,
    name: &str,
    backend_value: &str,
) -> std::path::PathBuf {
    let project_root = parent.join(name);
    let decapod_dir = project_root.join(".decapod");
    fs::create_dir_all(&decapod_dir).expect("create .decapod");
    fs::write(
        decapod_dir.join("config.toml"),
        format!(
            r#"
[repo]
product_name = "{name}"
backend = "{backend_value}"
"#
        ),
    )
    .expect("write config.toml");
    project_root
}

#[test]
fn darkmatter_and_cloud_alias_run_via_memoria_core_without_git_or_sqlite() {
    for (idx, backend_val) in ["darkmatter", "cloud"].iter().enumerate() {
        let sandbox = TempDir::new().expect("tempdir");
        let name = format!("dm-unified-{idx}");
        let project_root = init_non_git_cloud_project(sandbox.path(), &name, backend_val);
        let store_root = project_root.join(".decapod").join("data");
        let store = Store {
            kind: StoreKind::Repo,
            root: store_root.clone(),
        };

        // Zero `.git` anywhere in sandbox.
        assert!(!project_root.join(".git").exists());
        let broker = DbBroker::new(&store_root);
        assert!(broker.is_cloud());
        assert!(broker.is_memoria_backed());
        assert!(state_runtime::is_memoria_backed_project(&project_root));
        // Emitted canonical backend string remains "darkmatter" even when configured as "cloud".
        assert_eq!(broker.effective_backend().as_str(), "darkmatter");

        let scope = format!("DecapodLabs/{name}");
        let transport = register_in_memory_cloud_for_project(&project_root, &scope);

        // 1. Git-style Memoria boundary gates are bypassed cleanly.
        let loc = memoria_bridge::resolve_project_memoria_root(&project_root)
            .expect("darkmatter/cloud project must resolve Memoria location without .git");
        assert!(loc.repo_id.starts_with("darkmatter:"));
        assert!(!loc.is_linked_worktree);

        // 2. Open unified Memoria Cloud state repository.
        let sidecar = state_runtime::open_memoria_state_for_project(&project_root)
            .expect("open Memoria Cloud state");
        assert!(sidecar.is_cloud_memoria());
        assert!(!sidecar.requires_git_gates());
        let driver = sidecar.cloud_driver().expect("cloud driver attached");
        assert_eq!(driver.backend_kind(), MemoriaBackendKind::CloudObjectStore);

        let manifest = sidecar.read_manifest().expect("read manifest from cloud");
        assert_eq!(manifest.project_repo_name, name);
        assert_eq!(manifest.state_repo_name, format!("memoria-cloud://{scope}"));

        // 3. Full TODO lifecycle over Memoria Cloud hot frontier + atomic ref CAS.
        let add_cmd = TodoCommand::Add {
            title: "Ship inverted Memoria Cloud crate graph".to_string(),
            description: "Route darkmatter/cloud strictly through memoria-core 0.5.0".to_string(),
            priority: "high".to_string(),
            tags: "memoria,cloud,2725".to_string(),
            owner: "agent-alpha".to_string(),
            due: None,
            r#ref: String::new(),
            scope: "src/decapod/core".to_string(),
            dir: Some(project_root.to_string_lossy().to_string()),
            depends_on: String::new(),
            blocks: String::new(),
            parent: None,
            one_shot: 0,
        };
        let add_res = todo::add_task_for_actor(&store_root, &add_cmd, Some("agent-alpha"))
            .expect("add_task via memoria cloud");
        let task_id = add_res["id"].as_str().expect("task id").to_string();

        let listed = todo::list_tasks(&store_root, None, None, None, None, None)
            .expect("list_tasks via memoria cloud");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, task_id);

        // Single-winner exclusive CAS claim + loser conflict.
        let claimed = todo::claim_task(&store_root, &task_id, "agent-alpha", ClaimMode::Exclusive)
            .expect("agent-alpha claim succeeds");
        assert_eq!(claimed["status"], "ok");

        let conflict = todo::claim_task(&store_root, &task_id, "agent-beta", ClaimMode::Exclusive)
            .expect("agent-beta claim returns structured conflict");
        assert_eq!(conflict["status"], "conflict");

        let edited = todo::edit_task(
            &store_root,
            &task_id,
            Some("Ship inverted Memoria Cloud crate graph v1"),
            None,
            None,
            None,
        )
        .expect("edit_task via memoria cloud");
        assert_eq!(edited["status"], "ok");

        let commented = todo::comment_task(
            &store_root,
            &task_id,
            "Propodus BYTEA Glacier v2 cloud commit verified",
        )
        .expect("comment_task via memoria cloud");
        assert_eq!(commented["status"], "ok");

        // 4. Full Knowledge lifecycle + 1-RTT indexed lookup & strict plane wall.
        let added = knowledge::add_knowledge(
            &store,
            AddKnowledgeParams {
                id: "k_dm_inverted_graph",
                title: "Crate-Graph Inversion Architecture",
                content: "STORAGE EXTERNAL BYTEA Glacier v2 via memoria-core CloudObjectStoreBackend",
                provenance: "file:src/decapod/core/memoria_cloud.rs",
                claim_id: None,
                merge_key: Some("arch/cloud-inversion"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
        )
        .expect("add_knowledge via memoria cloud");
        assert_eq!(added.id, "k_dm_inverted_graph");

        let hits = knowledge::search_knowledge(
            &store,
            "BYTEA Glacier",
            SearchOptions {
                as_of: None,
                window_days: None,
                rank: "relevance",
            },
        )
        .expect("search_knowledge via memoria cloud");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "k_dm_inverted_graph");

        let fetched = knowledge::get_knowledge(&store, "k_dm_inverted_graph")
            .expect("get_knowledge")
            .expect("entry must exist");
        assert!(fetched.content.contains("CloudObjectStoreBackend"));

        let ctx_packet = knowledge::resolve_context(
            &store,
            &project_root,
            Some("Propodus BYTEA"),
            Some(&task_id),
            &[],
            None,
        )
        .expect("resolve_context via memoria cloud");
        assert_eq!(ctx_packet.status, "ok");
        assert!(
            ctx_packet
                .records
                .iter()
                .any(|e| e.id == "k_dm_inverted_graph")
        );

        // Verify 1-RTT indexed lookup + AdvisoryMemory vs ControlPlane authority wall!
        let adv = driver
            .query_indexed_records(RecordLookupQuery {
                required_plane: Some(DatagramPlane::AdvisoryMemory),
                terms: vec!["bytea".into(), "glacier".into()],
                include_objects: true,
                limit: 10,
                ..Default::default()
            })
            .expect("1-RTT advisory lookup");
        assert_eq!(adv.records.len(), 1);
        assert_eq!(
            adv.records[0].entry_id.as_deref(),
            Some("k_dm_inverted_graph")
        );
        assert_eq!(adv.records[0].plane, DatagramPlane::AdvisoryMemory);
        assert!(
            !adv.objects.is_empty(),
            "1-RTT include_objects must return SHA-256-verified segment object"
        );

        let ctrl = driver
            .query_indexed_records(RecordLookupQuery {
                required_plane: Some(DatagramPlane::ControlPlane),
                terms: vec!["propodus".into(), "bytea".into()],
                limit: 10,
                ..Default::default()
            })
            .expect("1-RTT control plane lookup");
        assert!(!ctrl.records.is_empty());
        for row in &ctrl.records {
            assert_eq!(row.plane, DatagramPlane::ControlPlane);
            assert_ne!(
                row.entry_id.as_deref(),
                Some("k_dm_inverted_graph"),
                "AdvisoryMemory record MUST NEVER leak into ControlPlane queries"
            );
        }

        // 5. Hash-chained ledger append & verified streaming through Memoria Cloud.
        let e1 = driver
            .append_ledger(
                LedgerAppendRequest::from_json(
                    "decapod/governance/audit",
                    "claim.verified",
                    &json!({"task_id": task_id, "step": 1}),
                )
                .expect("ledger req 1"),
            )
            .expect("append ledger entry 1");
        let e2 = driver
            .append_ledger(
                LedgerAppendRequest::from_json(
                    "decapod/governance/audit",
                    "claim.verified",
                    &json!({"task_id": task_id, "step": 2}),
                )
                .expect("ledger req 2"),
            )
            .expect("append ledger entry 2");
        assert_eq!(e1.seq, 1);
        assert_eq!(e2.seq, 2);
        assert_eq!(e2.prev_entry_sha256, e1.entry_sha256);

        let page = driver
            .stream_ledger(LedgerReadQuery::new("decapod/governance/audit"))
            .expect("stream verified ledger");
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.head_sha256, e2.entry_sha256);

        // 6. Policy grants & single-use receipt CAS.
        let approval = PolicyApprovalRecord {
            approval_id: "apr_dm_2725".to_string(),
            action_fingerprint: "fp_cloud_inversion".to_string(),
            actor: "maintainer".to_string(),
            ts: "2026-12-26T00:00:00Z".to_string(),
            scope: "global".to_string(),
            expires_at: None,
        };
        sidecar
            .record_approval(&approval)
            .expect("record policy approval");
        assert_eq!(sidecar.list_approvals().expect("list approvals").len(), 1);

        let receipt = PolicyTransitionReceiptState {
            receipt_digest: "sha256:single_use_2725".to_string(),
            transition_id: "tr_2725".to_string(),
            approval_id: "apr_dm_2725".to_string(),
            scope: "global".to_string(),
            single_use: true,
            consumed_at: "2026-12-26T00:01:00Z".to_string(),
            revoked_at: None,
            receipt_json: r#"{"ok":true}"#.to_string(),
        };
        sidecar
            .consume_transition_receipt_cas(&receipt, Some(&approval))
            .expect("first consume succeeds");
        let replay_err = sidecar
            .consume_transition_receipt_cas(&receipt, None)
            .expect_err("single-use replay must fail closed");
        assert!(
            replay_err
                .to_string()
                .contains("POLICY_RECEIPT_ALREADY_CONSUMED"),
            "unexpected replay error: {replay_err}"
        );

        // 7. Verify storage calls & ZERO local Git/SQLite leakage!
        assert!(transport.write_call_count() >= 5);
        assert!(transport.read_call_count() >= 5);
        assert!(transport.object_count() >= 6);
        assert!(transport.ref_count() >= 4);
        assert!(!project_root.join(".git").exists());
        assert!(!project_root.join(".decapod/data/decapod.db").exists());
        assert!(!project_root.join(".decapod/memoria").exists());
        assert!(!sandbox.path().join(format!("{name}.decapod")).exists());

        unregister_backend_for_project(&project_root);
    }
}

#[test]
fn fail_closed_uri_and_unauthenticated_negative_controls() {
    // Missing/empty cloud origin URI fails closed.
    let empty_err = validate_cloud_origin_uri("   ").expect_err("blank URI must fail");
    assert!(matches!(empty_err, DecapodError::CloudAuth(_)));
    assert!(empty_err.to_string().contains("CLOUD_ORIGIN_MISSING"));

    // Non-HTTP(S) scheme fails closed.
    let scheme_err =
        validate_cloud_origin_uri("file:///etc/passwd").expect_err("file:// URI must fail");
    assert!(scheme_err.to_string().contains("CLOUD_ORIGIN_INVALID"));

    // Credential-bearing URIs fail closed before any transport is built.
    for bad_uri in [
        "https://user:secret-password@api.decapodlabs.ai",
        "http://bearer-token@127.0.0.1:8080",
        "https://admin:@cloud.example.com/v1",
    ] {
        let err = validate_cloud_origin_uri(bad_uri).expect_err("credential URI must fail");
        assert!(
            err.to_string()
                .contains("CLOUD_ORIGIN_CREDENTIALS_FORBIDDEN"),
            "unexpected error for {bad_uri}: {err}"
        );
        assert!(
            !err.to_string().contains("secret-password")
                && !err.to_string().contains("bearer-token"),
            "error must not leak inline credentials: {err}"
        );
    }

    // Valid origin normalizes trailing slash cleanly.
    assert_eq!(
        validate_cloud_origin_uri("https://api.decapodlabs.ai/").unwrap(),
        "https://api.decapodlabs.ai"
    );

    // Unauthenticated darkmatter project fails closed without creating local SQLite or Git sidecar.
    let sandbox = TempDir::new().expect("tempdir");
    let project_root = init_non_git_cloud_project(sandbox.path(), "unauth-repo", "darkmatter");
    let err = MemoriaCloudDriver::open_for_project(&project_root)
        .expect_err("unauthenticated darkmatter project must fail closed");
    assert!(
        matches!(err, DecapodError::CloudAuth(_) | DecapodError::Config(_)),
        "expected fail-closed auth/config error, got: {err}"
    );
    assert!(!project_root.join(".decapod/data/decapod.db").exists());
    assert!(!sandbox.path().join("unauth-repo.decapod").exists());
}

#[cfg(feature = "supabase-cloud")]
mod loopback_propodus_e2e {
    use super::*;
    use decapod::core::sidecar_state::SidecarStateRepo;
    use memoria_core::storage_backend::{ArchiveFormat, InMemoryBackend, MAX_NATIVE_OBJECT_BYTES};
    use serde_json::Value;
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use std::thread::JoinHandle;
    use std::time::Duration;

    #[derive(Clone, Debug)]
    struct CapturedHttpCall {
        path: String,
        body: Value,
        raw_object_bytes: usize,
    }

    struct LoopbackPropodusServer {
        origin: String,
        calls: Arc<Mutex<Vec<CapturedHttpCall>>>,
        inject_error: Arc<Mutex<Option<(u16, Value)>>>,
        corrupt_next_read_object: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
    }

    impl LoopbackPropodusServer {
        fn start(expected_bearer: &'static str, expected_apikey: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            listener.set_nonblocking(true).expect("nonblocking");
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let calls = Arc::new(Mutex::new(Vec::new()));
            let scopes: Arc<Mutex<BTreeMap<String, InMemoryBackend>>> =
                Arc::new(Mutex::new(BTreeMap::new()));
            let inject_error: Arc<Mutex<Option<(u16, Value)>>> = Arc::new(Mutex::new(None));
            let corrupt_next_read_object = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));

            let w_calls = Arc::clone(&calls);
            let w_scopes = Arc::clone(&scopes);
            let w_inject = Arc::clone(&inject_error);
            let w_corrupt = Arc::clone(&corrupt_next_read_object);
            let w_stop = Arc::clone(&stop);

            let worker = std::thread::spawn(move || {
                while !w_stop.load(Ordering::Relaxed) {
                    let mut stream = match listener.accept() {
                        Ok((s, _)) => s,
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        Err(err) => panic!("loopback accept failed: {err}"),
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();

                    let mut buf = Vec::new();
                    let header_end = loop {
                        let mut chunk = [0u8; 8192];
                        let n = stream.read(&mut chunk).unwrap();
                        if n == 0 {
                            break 0;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    if header_end == 0 {
                        continue;
                    }
                    let header_text = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let lower = header_text.to_ascii_lowercase();
                    let first_line = header_text.lines().next().unwrap_or("");
                    let path = first_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();

                    let content_len = lower
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while buf.len() < header_end + content_len {
                        let mut chunk = [0u8; 8192];
                        let n = stream.read(&mut chunk).unwrap();
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let body_bytes = &buf[header_end..header_end + content_len];
                    let raw_json: Value = serde_json::from_slice(body_bytes).unwrap_or(Value::Null);
                    let payload = raw_json.get("request").cloned().unwrap_or(raw_json);

                    // Enforce auth headers on every Memoria RPC call.
                    let expected_auth = format!(
                        "authorization: bearer {}",
                        expected_bearer.to_ascii_lowercase()
                    );
                    let expected_key = format!("apikey: {}", expected_apikey.to_ascii_lowercase());
                    if !lower.contains(&expected_auth) || !lower.contains(&expected_key) {
                        let body = json!({
                            "code": "PGRST301",
                            "message": "internal-secret-must-never-leak unauthorized bearer"
                        })
                        .to_string();
                        let _ = write!(
                            stream,
                            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        continue;
                    }

                    if let Some((status, err_val)) = w_inject.lock().unwrap().clone() {
                        let body = err_val.to_string();
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        continue;
                    }

                    assert_eq!(
                        payload["schema_version"].as_str(),
                        Some(MEMORIA_OBJECT_STORE_SCHEMA_VERSION),
                        "expected memoria.object-store.v1 envelope on {path}"
                    );
                    let scope = payload
                        .get("repository_scope")
                        .or_else(|| payload.get("project_id"))
                        .and_then(Value::as_str)
                        .expect("repository_scope required")
                        .to_string();
                    let raw_object_bytes: usize = payload
                        .get("objects")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|o| o.get("byte_len").and_then(Value::as_u64))
                                .map(|n| n as usize)
                                .sum()
                        })
                        .unwrap_or(0);

                    w_calls.lock().unwrap().push(CapturedHttpCall {
                        path: path.clone(),
                        body: payload.clone(),
                        raw_object_bytes,
                    });

                    let mut scope_map = w_scopes.lock().unwrap();
                    let store = scope_map.entry(scope).or_default();

                    let (status, mut resp_json) = match path.as_str() {
                        "/rest/v1/rpc/propodus_memoria_write_v1" => {
                            match store.handle_wire_write(&payload) {
                                Ok(v) => (200, v),
                                Err(e) => (400, json!({"ok": false, "detail": e})),
                            }
                        }
                        "/rest/v1/rpc/propodus_memoria_read_v1" => {
                            match store.handle_wire_read(&payload) {
                                Ok(v) => (200, v),
                                Err(e) => (400, json!({"ok": false, "detail": e})),
                            }
                        }
                        other => panic!("unexpected loopback path: {other}"),
                    };

                    if path == "/rest/v1/rpc/propodus_memoria_read_v1"
                        && resp_json
                            .get("objects")
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty())
                        && w_corrupt.swap(false, Ordering::SeqCst)
                        && let Some(arr) =
                            resp_json.get_mut("objects").and_then(Value::as_array_mut)
                        && let Some(first) = arr.first_mut()
                    {
                        // Corrupt the returned bytes while keeping the declared SHA-256 intact!
                        first["data_b64"] = json!(decapod::core::memoria_cloud::base64_encode(
                            b"TAMPERED_PAYLOAD_BYTES"
                        ));
                        first["byte_len"] = json!(b"TAMPERED_PAYLOAD_BYTES".len());
                    }

                    let body = resp_json.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            });

            Self {
                origin,
                calls,
                inject_error,
                corrupt_next_read_object,
                stop,
                worker: Some(worker),
            }
        }
    }

    impl Drop for LoopbackPropodusServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = self.worker.take() {
                let _ = handle.join();
            }
        }
    }

    #[test]
    fn loopback_dactyl_cloud_transport_proves_migration_137_batching_isolation_and_fail_closed() {
        let server =
            LoopbackPropodusServer::start("loopback-bearer-2725", "sb_publishable_loopback_2725");

        // 1. Negative control: blank bearer fails closed before any HTTP call.
        let unauth_err = MemoriaCloudDriver::open_from_origin_and_key(
            &server.origin,
            "sb_publishable_loopback_2725",
            "DecapodLabs/repo-alpha",
            "   ",
            false,
            None,
            "agent-alpha",
        )
        .expect_err("blank bearer must fail closed");
        assert!(matches!(unauth_err, DecapodError::CloudAuth(_)));
        assert!(
            unauth_err
                .to_string()
                .contains("CLOUD_PRINCIPAL_UNVERIFIED")
        );
        assert!(server.calls.lock().unwrap().is_empty());

        // 2. Open two isolated repositories against the SAME loopback Propodus endpoint!
        let driver_alpha = MemoriaCloudDriver::open_from_origin_and_key(
            &server.origin,
            "sb_publishable_loopback_2725",
            "DecapodLabs/repo-alpha",
            "loopback-bearer-2725",
            false,
            None,
            "agent-alpha",
        )
        .expect("open repo-alpha via DactylCloudTransport");
        let driver_beta = MemoriaCloudDriver::open_from_origin_and_key(
            &server.origin,
            "sb_publishable_loopback_2725",
            "DecapodLabs/repo-beta",
            "loopback-bearer-2725",
            false,
            None,
            "agent-beta",
        )
        .expect("open repo-beta via DactylCloudTransport");

        let repo_alpha = SidecarStateRepo::open_cloud_memoria(driver_alpha.clone(), "repo-alpha")
            .expect("bootstrap repo-alpha over loopback HTTP");
        let repo_beta = SidecarStateRepo::open_cloud_memoria(driver_beta.clone(), "repo-beta")
            .expect("bootstrap repo-beta over loopback HTTP");

        // 3. Verify Migration 137 `payload_b64` hash-chained ledger over loopback HTTP!
        let l1 = driver_alpha
            .append_ledger(
                LedgerAppendRequest::from_json(
                    "decapod/governance/audit",
                    "delivery.verified",
                    &json!({"pr": 2725, "repo": "repo-alpha"}),
                )
                .expect("ledger req"),
            )
            .expect("append ledger over loopback HTTP");
        assert_eq!(l1.seq, 1);
        let streamed = driver_alpha
            .stream_ledger(LedgerReadQuery::new("decapod/governance/audit"))
            .expect("stream ledger over loopback HTTP");
        assert_eq!(streamed.entries.len(), 1);
        assert_eq!(streamed.entries[0].entry_sha256, l1.entry_sha256);

        // Verify the wire request actually sent `payload_b64` on `propodus_memoria_write_v1`!
        {
            let calls = server.calls.lock().unwrap();
            let ledger_write = calls
                .iter()
                .find(|c| {
                    c.path == "/rest/v1/rpc/propodus_memoria_write_v1"
                        && c.body
                            .get("ledger_appends")
                            .and_then(Value::as_array)
                            .is_some_and(|a| !a.is_empty())
                })
                .expect("expected propodus_memoria_write_v1 with ledger_appends");
            let append0 = &ledger_write.body["ledger_appends"][0];
            assert!(
                append0
                    .get("payload_b64")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty()),
                "Migration 137 ledger append MUST carry payload_b64: {append0}"
            );
        }

        // 4. Cross-repository isolation: repo-beta MUST NOT see repo-alpha's ledger or tasks!
        let beta_stream = driver_beta
            .stream_ledger(LedgerReadQuery::new("decapod/governance/audit"))
            .expect("stream empty repo-beta ledger");
        assert!(
            beta_stream.entries.is_empty(),
            "repo-alpha ledger MUST NOT leak into repo-beta"
        );
        assert_eq!(
            repo_alpha.read_manifest().unwrap().project_repo_name,
            "repo-alpha"
        );
        assert_eq!(
            repo_beta.read_manifest().unwrap().project_repo_name,
            "repo-beta"
        );
        assert!(repo_beta.load_frontier_state().unwrap().tasks.is_empty());

        // 5. Verify 1 MiB cloud archive write batch cap (`DecapodLabs/memoria#257`):
        // Seal a 2.5 MiB payload across 5 x 512 KiB chunks; every single HTTP write batch
        // MUST stay <= 1 MiB raw bytes, and reassembly must match byte-for-byte!
        let archive_payload: Vec<u8> = (0..(2_560 * 1024))
            .map(|i| ((i * 31 + 17) & 0xff) as u8)
            .collect();
        let before_write_count = server
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.path == "/rest/v1/rpc/propodus_memoria_write_v1")
            .count();
        let sealed = driver_alpha
            .seal_chunked_archive(
                "archive-2725-batch-cap",
                ArchiveFormat::SnapshotV1,
                &archive_payload,
                512 * 1024,
                5,
                None,
                None,
                json!({"suite": "darkmatter_memoria_cloud"}),
            )
            .expect("seal 2.5 MiB archive over loopback HTTP");
        assert_eq!(sealed.chunk_keys.len(), 5);
        assert_eq!(sealed.total_bytes, archive_payload.len() as u64);

        let archive_writes: Vec<CapturedHttpCall> = server
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.path == "/rest/v1/rpc/propodus_memoria_write_v1")
            .skip(before_write_count)
            .cloned()
            .collect();
        assert!(
            archive_writes.len() >= 3,
            "2.5 MiB archive must split across >= 3 batches under 1 MiB cap, got {}",
            archive_writes.len()
        );
        for (idx, call) in archive_writes.iter().enumerate() {
            assert!(
                call.raw_object_bytes <= MAX_NATIVE_OBJECT_BYTES,
                "archive write batch #{idx} sent {} raw bytes (> 1 MiB cap {})",
                call.raw_object_bytes,
                MAX_NATIVE_OBJECT_BYTES
            );
        }

        let (read_rec, reassembled) = driver_alpha
            .read_reassembled_archive("archive-2725-batch-cap")
            .expect("reassemble 2.5 MiB archive over loopback HTTP");
        assert_eq!(read_rec.archive_sha256, sealed.archive_sha256);
        assert_eq!(reassembled, archive_payload);

        // 6. Fail-closed SHA-256 tamper detection on read!
        server
            .corrupt_next_read_object
            .store(true, Ordering::SeqCst);
        let corrupt_err = driver_alpha
            .read_reassembled_archive("archive-2725-batch-cap")
            .expect_err("tampered object payload MUST fail SHA-256 verification");
        assert!(
            corrupt_err.to_string().contains("MEMORIA_OBJECT_CORRUPT")
                || corrupt_err.to_string().contains("content_digest_mismatch")
                || corrupt_err.to_string().contains("mismatch"),
            "unexpected corruption error: {corrupt_err}"
        );

        // 7. Fail-closed HTTP 401 rejection without leaking raw server secret!
        *server.inject_error.lock().unwrap() = Some((
            401,
            json!({"code": "PGRST301", "message": "private-server-secret-token-xyz revoked"}),
        ));
        let auth_err = driver_alpha
            .resolve_ref("refs/decapod/frontier/active")
            .expect_err("401 must fail closed");
        assert!(matches!(auth_err, DecapodError::CloudAuth(_)));
        assert!(
            !auth_err
                .to_string()
                .contains("private-server-secret-token-xyz"),
            "raw server error detail must NEVER leak: {auth_err}"
        );
    }
}
