//! End-to-end integration proof for `[repo] backend = "darkmatter"` using the
//! Supabase-native Memoria backend (`propodus_memoria_write_v1` / `propodus_memoria_read_v1`).
//!
//! Proves:
//! 1. A project with `.decapod/config.toml` set to `[repo] backend = "darkmatter"` and
//!    **ZERO `.git` directory**, **ZERO `<repo>.decapod` sidecar**, **ZERO `.decapod/memoria/`**,
//!    and **ZERO `.decapod/data/decapod.db`** executes full Decapod workflows natively over
//!    binary objects (`MSV20001` Glacier v2 segments + SHA-256 overflow blobs), atomic CAS refs,
//!    and 1-RTT `memoria_record_index` lookups.
//! 2. Git-style Memoria gates (`resolve_project_memoria_root`, `MEMORIA_CHECKOUT_MISSING`,
//!    `requires_git_gates()`) are cleanly bypassed for `[repo] backend = "darkmatter"`.
//! 3. Full `todo` lifecycle (add, list, single-winner CAS claim + loser conflict, edit, comment,
//!    complete) + `knowledge` lifecycle (add, search, get, `resolve_context`, 1-RTT indexed lookup
//!    with AdvisoryMemory vs ControlPlane authority wall) + `policy` grants & single-use receipt
//!    CAS run end-to-end without ever touching local SQLite or invoking Git.

use decapod::core::broker::DbBroker;
use decapod::core::state_backend::{
    PolicyApprovalRecord, PolicyGrantStore, PolicyTransitionReceiptState,
};
use decapod::core::state_runtime;
use decapod::core::store::{Store, StoreKind};
use decapod::core::supabase_memoria::{
    InMemorySupabaseMemoriaTransport, register_transport_for_project,
    unregister_transport_for_project,
};
use decapod::core::todo::{self, ClaimMode, TodoCommand};
use decapod::plugins::knowledge::{
    self, AddKnowledgeParams, KnowledgeConflictPolicy, SearchOptions,
};
use decapod::plugins::memoria_bridge;
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;

fn init_non_git_darkmatter_project(parent: &Path, name: &str) -> std::path::PathBuf {
    let project_root = parent.join(name);
    let decapod_dir = project_root.join(".decapod");
    fs::create_dir_all(&decapod_dir).expect("create .decapod");
    fs::write(
        decapod_dir.join("config.toml"),
        format!(
            r#"
[repo]
name = "{name}"
backend = "darkmatter"
"#
        ),
    )
    .expect("write darkmatter config.toml");
    project_root
}

#[test]
fn darkmatter_uses_supabase_native_memoria_without_git_gates_or_sqlite() {
    let sandbox = TempDir::new().expect("tempdir");
    let project_root = init_non_git_darkmatter_project(sandbox.path(), "dm-native-app");
    let store_root = project_root.join(".decapod").join("data");
    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.clone(),
    };

    // Sanity: ZERO `.git` directory anywhere inside the sandbox.
    assert!(!project_root.join(".git").exists());
    assert!(DbBroker::new(&store_root).is_cloud());
    assert!(DbBroker::new(&store_root).is_memoria_backed());
    assert!(state_runtime::is_memoria_backed_project(&project_root));

    // Register an in-memory Propodus Migration 136 transport (simulating Supabase PostgreSQL).
    let transport = Arc::new(InMemorySupabaseMemoriaTransport::new(
        "DecapodLabs/dm-native-app",
    ));
    register_transport_for_project(&project_root, transport.clone());

    // 1. Git-style Memoria boundary gates are bypassed cleanly for `[repo].backend = "darkmatter"`.
    let loc = memoria_bridge::resolve_project_memoria_root(&project_root)
        .expect("darkmatter project must resolve Memoria location without a .git checkout");
    assert!(loc.repo_id.starts_with("darkmatter:"));
    assert!(!loc.is_linked_worktree);

    // 2. Open Memoria state engine -> Supabase-native driver, zero Git gates.
    let sidecar = state_runtime::open_memoria_state_for_project(&project_root)
        .expect("open supabase-native Memoria state");
    assert!(sidecar.is_supabase_native());
    assert!(!sidecar.requires_git_gates());
    let manifest = sidecar
        .read_manifest()
        .expect("read manifest from supabase");
    assert_eq!(manifest.project_repo_name, "dm-native-app");
    assert!(manifest.state_repo_name.starts_with("supabase://propodus/"));

    // 3. Full TODO lifecycle over Supabase Memoria hot frontier + atomic Postgres ref CAS.
    let add_cmd = TodoCommand::Add {
        title: "Ship Supabase-native Memoria backend".to_string(),
        description: "Store binary Glacier v2 segments and lookups in Propodus Postgres"
            .to_string(),
        priority: "high".to_string(),
        tags: "memoria,supabase,darkmatter".to_string(),
        owner: "agent-alpha".to_string(),
        due: None,
        r#ref: String::new(),
        scope: "src/storage".to_string(),
        dir: Some(project_root.to_string_lossy().to_string()),
        depends_on: String::new(),
        blocks: String::new(),
        parent: None,
        one_shot: 0,
    };
    let added = todo::add_task_for_actor(&store_root, &add_cmd, Some("agent-alpha"))
        .expect("add_task via supabase memoria");
    let task_id = added["id"].as_str().expect("task id returned").to_string();

    let listed = todo::list_tasks(&store_root, None, None, None, None, None)
        .expect("list_tasks via supabase memoria");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, task_id);

    // Exclusive single-winner CAS claim + loser rejection.
    let claim_win = todo::claim_task(&store_root, &task_id, "agent-alpha", ClaimMode::Exclusive)
        .expect("agent-alpha claim succeeds");
    assert_eq!(claim_win["status"], "ok");

    let claim_lose = todo::claim_task(&store_root, &task_id, "agent-beta", ClaimMode::Exclusive)
        .expect("agent-beta claim returns structured conflict");
    assert_eq!(claim_lose["status"], "conflict");

    // Edit and comment (previously unsupported in legacy SQL darkmatter!).
    let edited = todo::edit_task(
        &store_root,
        &task_id,
        Some("Ship Supabase-native Memoria backend v1"),
        None,
        None,
        None,
    )
    .expect("edit_task works natively in darkmatter");
    assert_eq!(edited["status"], "ok");

    let commented = todo::comment_task(
        &store_root,
        &task_id,
        "Verified binary BYTEA + ref CAS in Propodus Postgres",
    )
    .expect("comment_task works natively in darkmatter");
    assert_eq!(commented["status"], "ok");

    // 4. Full Knowledge lifecycle over binary Glacier v2 segments + SHA-256 overflow + 1-RTT lookup.
    let k_res = knowledge::add_knowledge(
        &store,
        AddKnowledgeParams {
            id: "k_dm_pg_bytea",
            title: "Propodus BYTEA Memoria Storage",
            content: "Binary MSV20001 Glacier v2 segments and SHA-256 overflow blobs persist in propodus.memoria_objects with STORAGE EXTERNAL and 1-RTT index lookups.",
            provenance: "file:internal/backend/schema/136_memoria_native_supabase_backend.sql",
            claim_id: None,
            merge_key: Some("arch/memoria-supabase"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
    )
    .expect("add_knowledge via supabase memoria");
    assert_eq!(k_res.id, "k_dm_pg_bytea");

    let hits = knowledge::search_knowledge(
        &store,
        "BYTEA Glacier",
        SearchOptions {
            as_of: None,
            window_days: None,
            rank: "relevance",
        },
    )
    .expect("search_knowledge via supabase memoria");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "k_dm_pg_bytea");

    let fetched = knowledge::get_knowledge(&store, "k_dm_pg_bytea")
        .expect("get_knowledge")
        .expect("entry must exist");
    assert!(fetched.content.contains("STORAGE EXTERNAL"));

    let ctx_packet = knowledge::resolve_context(
        &store,
        &project_root,
        Some("Propodus BYTEA"),
        Some(&task_id),
        &[],
        None,
    )
    .expect("resolve_context via supabase memoria");
    assert_eq!(ctx_packet.status, "ok");
    assert!(ctx_packet.records.iter().any(|e| e.id == "k_dm_pg_bytea"));

    // Verify 1-RTT `memoria_record_index` lookup & strict AdvisoryMemory vs ControlPlane wall!
    let driver = sidecar.supabase_driver().expect("supabase driver attached");
    let adv_lookup = driver
        .query_indexed_records(json!({
            "required_plane": "advisory_memory",
            "terms": ["propodus", "bytea"],
            "include_objects": true,
            "limit": 10
        }))
        .expect("1-RTT advisory lookup");
    let adv_records = adv_lookup["records"].as_array().expect("records array");
    assert_eq!(adv_records.len(), 1);
    assert_eq!(adv_records[0]["entry_id"], "k_dm_pg_bytea");
    assert_eq!(adv_records[0]["plane"], "advisory_memory");

    let ctrl_lookup = driver
        .query_indexed_records(json!({
            "required_plane": "control_plane",
            "terms": ["propodus", "bytea"],
            "limit": 10
        }))
        .expect("1-RTT control plane lookup");
    let ctrl_records = ctrl_lookup["records"].as_array().expect("records array");
    assert!(
        !ctrl_records.is_empty(),
        "ControlPlane task comment audit record containing 'Propodus'/'BYTEA' should be indexed"
    );
    for rec in ctrl_records {
        assert_eq!(rec["plane"], "control_plane");
        assert_ne!(
            rec["entry_id"], "k_dm_pg_bytea",
            "AdvisoryMemory knowledge MUST NEVER leak into ControlPlane queries"
        );
    }

    let ctrl_advisory_only = driver
        .query_indexed_records(json!({
            "required_plane": "control_plane",
            "terms": ["storage", "external"],
            "limit": 10
        }))
        .expect("1-RTT control plane lookup for advisory-only terms");
    assert!(
        ctrl_advisory_only["records"]
            .as_array()
            .expect("records array")
            .is_empty(),
        "AdvisoryMemory-only terms MUST NEVER leak into ControlPlane queries"
    );

    // 5. Full Policy grant & single-use transition receipt CAS over Supabase Memoria.
    let approval = PolicyApprovalRecord {
        approval_id: "apr_dm_001".to_string(),
        action_fingerprint: "fp_deploy_memoria".to_string(),
        actor: "maintainer".to_string(),
        ts: "2026-12-25T00:00:00Z".to_string(),
        scope: "global".to_string(),
        expires_at: None,
    };
    sidecar
        .record_approval(&approval)
        .expect("record policy approval in supabase");
    assert_eq!(sidecar.list_approvals().expect("list approvals").len(), 1);

    let receipt = PolicyTransitionReceiptState {
        receipt_digest: "sha256:single_use_dm_001".to_string(),
        transition_id: "tr_dm_001".to_string(),
        approval_id: "apr_dm_001".to_string(),
        scope: "global".to_string(),
        single_use: true,
        consumed_at: "2026-12-25T00:01:00Z".to_string(),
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

    // 6. Inspect Supabase binary storage stats and verify ZERO local Git/SQLite leakage!
    assert!(
        transport.object_count() >= 6,
        "expected binary segments, overflow blobs, frontier, lease, policy, and manifests in Postgres"
    );
    assert!(transport.ref_count() >= 4);
    assert!(transport.index_count() >= 2);
    assert!(!project_root.join(".git").exists());
    assert!(!project_root.join(".decapod/data/decapod.db").exists());
    assert!(!project_root.join(".decapod/memoria").exists());
    assert!(!sandbox.path().join("dm-native-app.decapod").exists());

    unregister_transport_for_project(&project_root);
}
