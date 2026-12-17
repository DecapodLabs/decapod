//! End-to-end unit & integration test suite for Horizon-1 Wave 2:
//! - DecapodLabs/decapod#2446: Commit-Throughline 22-entity, 6-stratum Causal Graph
//!   (`decapod.causal-graph.v1`), dual SHA-1 & SHA-256 revision anchoring,
//!   rebuildable `causal_edges`, and local-first zero-egress observation ingest seam.
//! - DecapodLabs/decapod#2447: 5 Native Zero-Write Inquisitions (`impact`,
//!   `coverage`, `root_cause`, `delivery_chain`, `handoff`) across CLI, RPC, MCP,
//!   and bounded context capsules with strict zero-write invariance and epistemic
//!   zero-fabrication honesty.

use decapod::core::agent_interop::mcp::{McpFramingMode, McpServer, McpServerConfig};
use decapod::core::capsule_policy::CapsulePolicyBinding;
use decapod::core::causal_attribution::{
    AttributionVerdictKind, CausalFindingCode, ObservationWindow, SdlcAttributionMetric,
    SdlcAttributionScope, SdlcCausalAttributionRequest, SdlcCausalEventRef, SdlcCausalWarrant,
    TimestampProvenance, WarrantKind, evaluate_sdlc_causal_attribution,
};
use decapod::core::causal_graph::{
    AnchorStatus, CAUSAL_GRAPH_SCHEMA_VERSION, CausalGraphQuery, CommitHashAlg,
    ExternalObservationIngestInput, RevisionAnchor, ensure_causal_graph_tables,
    ingest_external_observation, project_causal_graph_readonly, rebuild_causal_edges_projection,
    validate_commit_sha,
};
use decapod::core::context_capsule::query_embedded_capsule_with_inquisitions;
use decapod::core::db::Connection;
use decapod::core::evidence_query::{
    CausalStratum, RelationshipBasis, SemanticEntityKind, TemporalFacets,
    lookup_relation_descriptor, semantic_relation_descriptors,
};
use decapod::core::inquisition::{
    CandidateHypothesisInput, CounterevidenceInputSpec, CoverageInquisitionQuery,
    DeliveryChainInquisitionQuery, DeliveryLinkKind, DeliveryLinkStatus, HandoffInquisitionQuery,
    HypothesisCategory, INQUISITION_SCHEMA_VERSION, ImpactInquisitionQuery, InquisitionKind,
    InquisitionQuerySpec, RootCauseInquisitionQuery, dispatch_inquisition_rpc_op,
    run_coverage_inquisition, run_delivery_chain_inquisition, run_handoff_inquisition,
    run_impact_inquisition, run_root_cause_inquisition,
};
use decapod::core::schemas;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::decide::{
    DecisionAssumption, DecisionProvenanceClass, MATERIAL_DECISION_SCHEMA_VERSION,
    MaterialDecisionAccount, MaterialDecisionDisposition, RejectedAlternative,
    initialize_decide_db, link_lesson_to_regression_task, record_material_decision, start_session,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
            "-c",
            "tag.forceSignAnnotated=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_test_repo() -> (TempDir, String) {
    let tmp = TempDir::new().expect("tempdir");
    let root = tmp.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "Inquisition Tester"]);
    git(root, &["config", "user.email", "tester@decapod.invalid"]);

    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub fn core_kernel() -> u32 { 42 }\n",
    )
    .unwrap();
    fs::write(root.join("README.md"), "# Test Repo\n").unwrap();

    // Minimal valid .decapod config, governance.json, living specs, and manifest
    fs::create_dir_all(root.join(".decapod/managed/specs")).unwrap();
    fs::create_dir_all(root.join(".decapod/data")).unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        r#"schema_version = "1.0.0"

[repo]
product_name = "test-kernel"
product_summary = "Deterministic causal graph test repository."
base_branch = "main"
backend = "local"
"#,
    )
    .unwrap();
    fs::write(
        root.join(".decapod/managed/specs/INTENT.md"),
        "# Intent\n\nImplements REQ-CAUSAL-01 and references `src/lib.rs`.\n",
    )
    .unwrap();
    fs::write(
        root.join(".decapod/managed/.manifest.json"),
        r#"{"schema_version":"1.0.0","specs":["INTENT.md"]}"#,
    )
    .unwrap();

    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "feat: initial commit"]);
    let head_sha = git(root, &["rev-parse", "HEAD"]);
    git(root, &["tag", "v0.1.0-test"]);

    let intent_obj = json!({
        "id": "intent:change_test_01",
        "raw_intent": "Deliver deterministic causal graph and zero-write inquisitions.",
        "refined_intent": "Deliver decapod.causal-graph.v1 and 5 native zero-write inquisitions.",
        "status": "refined",
        "boundaries": ["zero-write read path", "public open-source boundary"],
        "constraints": ["no synthetic percentages"],
        "acceptance_criteria": [],
        "assumptions": [],
        "out_of_scope": [],
        "proof_requirements": [],
        "instruction_origin": { "source_ref": "caller:test" },
        "created_sequence": 1,
        "updated_sequence": 2
    });

    // Build cryptographically valid TrajectoryArtifact and ValidationReceipt sections
    let mut traj_val = json!({
        "schema_version": "1.1.0",
        "run_id": "run_test_01",
        "task_id": "feat_test_00000001",
        "intent_id": "intent:change_test_01",
        "original_intent": "Deliver deterministic causal graph and zero-write inquisitions.",
        "derived_intent": "Deliver decapod.causal-graph.v1 and 5 native zero-write inquisitions.",
        "current_phase": "execution",
        "destination": "pull request",
        "active_boundaries": ["zero-write read path"],
        "repo_scope": ["root"],
        "inspected_files": ["src/lib.rs"],
        "modified_files": [],
        "declared_commands": [],
        "tool_calls": [],
        "checks": [],
        "evidence": [],
        "next_transitions": [],
        "proof_status": "no_checks_run",
        "verdicts": {
            "intent_alignment": "unassessed",
            "boundary_discipline": "unassessed",
            "shortcut_risk": "unassessed",
            "completion_proof": "unassessed"
        },
        "artifact_hash": "",
        "custody": {
            "schema_version": "1.1.0",
            "next_sequence": 2,
            "intents": {
                "intent:change_test_01": intent_obj.clone()
            },
            "events": [],
            "trajectories": {},
            "knowledge_candidates": []
        },
        "unresolved_assumptions": ["External SBOM publisher cadence is under 5 minutes"],
        "shortcut_risk_signals": []
    });
    let traj_art: decapod::core::trajectory::TrajectoryArtifact =
        serde_json::from_value(traj_val.clone()).expect("trajectory artifact");
    let traj_art = traj_art
        .with_recomputed_hash()
        .expect("recompute trajectory hash");
    traj_val = serde_json::to_value(&traj_art).expect("trajectory json");
    if let Some(custody) = traj_val.get_mut("custody").and_then(Value::as_object_mut) {
        custody.remove("intents");
    }

    let val_raw = json!({
        "schema_version": "1.0.0",
        "kind": "validation_receipt",
        "decapod_release": "0.193.0",
        "git_revision": head_sha,
        "repo_signal_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000001",
        "trajectory_run_id": "run_test_01",
        "trajectory_artifact_hash": traj_art.artifact_hash,
        "validation_epoch": {
            "schema_version": "1.0.0",
            "epoch_id": "epoch_test_01",
            "evaluator_identity": "test",
            "evaluator_set_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000002",
            "constitution_version": "0.193.0",
            "constitution_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000003",
            "validation_profile": "repo.pr-readiness.v1",
            "validation_profile_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000004",
            "proof_rubric": "default",
            "proof_rubric_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000005",
            "generated_specs_manifest_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000006",
            "generated_specs_fingerprint": "sha256:0000000000000000000000000000000000000000000000000000000000000007",
            "material_hashes": {}
        },
        "status": "ok",
        "pass_count": 1,
        "fail_count": 0,
        "warn_count": 0,
        "elapsed_ms": 10,
        "drift_findings": [],
        "temporary_artifacts_cleaned": 0,
        "receipt_hash": ""
    });
    let val_receipt: decapod::core::validate::ValidationReceipt =
        serde_json::from_value(val_raw).expect("validation receipt");
    let val_receipt = val_receipt
        .with_recomputed_hash()
        .expect("recompute validation receipt hash");
    let val_json = serde_json::to_value(&val_receipt).expect("validation json");

    // Seed canonical governance.json bound to the exact head_sha
    let gov = json!({
        "schema_version": "1.0.0",
        "change": {
            "id": "change_test_01",
            "base_commit": head_sha,
            "target_base": "main"
        },
        "claims": {
            "claim:zero-write": {
                "statement": "Inquisitions never mutate SQLite or workspace files.",
                "falsifier": "Any file hash or mtime changes after running an inquisition.",
                "status": "supported",
                "proof_refs": ["tests/causal_graph_inquisition_2446_2447.rs"]
            },
            "claim:open-obligation": {
                "statement": "Pending rollout verification.",
                "falsifier": "Unverified production rollout.",
                "status": "open",
                "proof_refs": []
            }
        },
        "checkpoints": [
            {
                "id": "cp-1",
                "summary": "Initial checkpoint",
                "input_digest": format!("sha256:{:064x}", 1u64),
                "proof_refs": ["tests/causal_graph_inquisition_2446_2447.rs"]
            }
        ],
        "intents": {
            "intent:change_test_01": {
                "id": "intent:change_test_01",
                "raw_intent": "Deliver deterministic causal graph and zero-write inquisitions.",
                "refined_intent": "Deliver decapod.causal-graph.v1 and 5 native zero-write inquisitions.",
                "status": "refined",
                "boundaries": ["zero-write read path", "public open-source boundary"],
                "constraints": ["no synthetic percentages"],
                "acceptance_criteria": [],
                "assumptions": [],
                "out_of_scope": [],
                "proof_requirements": [],
                "instruction_origin": { "source_ref": "caller:test" },
                "created_sequence": 1,
                "updated_sequence": 2
            }
        },
        "sections": {
            "plan": {
                "schema_version": "1.1.0",
                "title": "Test Causal Plan",
                "intent": "Deliver decapod.causal-graph.v1",
                "state": "APPROVED",
                "todo_ids": ["feat_test_00000001"],
                "proof_hooks": ["cargo test --test causal_graph_inquisition_2446_2447"],
                "phases": [],
                "human_questions": [],
                "deferred_questions": [],
                "stop_conditions": [],
                "unknowns": [],
                "unresolved_contradictions": [],
                "constraints": {
                    "file_touch_budget": null,
                    "forbidden_paths": []
                },
                "updated_at": "1797368509Z"
            },
            "trajectory": traj_val,
            "validation": val_json
        }
    });
    fs::write(
        root.join(".decapod/governance.json"),
        serde_json::to_string_pretty(&gov).unwrap(),
    )
    .unwrap();

    // Seed local SQLite database with tasks, obligations, decisions, health claims, proof events, knowledge
    let data = root.join(".decapod/data");
    decapod::core::todo::initialize_todo_db(&data).unwrap();
    decapod::plugins::health::initialize_health_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();
    decapod::core::obligation::initialize_obligation_db(&data).unwrap();
    decapod::core::db::initialize_knowledge_db(&data).unwrap();
    initialize_decide_db(&data).unwrap();
    decapod::plugins::federation::initialize_federation_db(&data).unwrap();

    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    decapod::core::events::ensure_tables(&conn).unwrap();
    conn.execute(
        "INSERT INTO tasks(id, hash, title, status, owner, assigned_to, created_at, updated_at, dir_path, scope)
         VALUES('feat_test_00000001', '01test', 'Build causal graph engine', 'open', 'agent-a', 'agent-a', '2026-12-15T00:00:00Z', '2026-12-15T00:00:00Z', '', 'src/lib.rs')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)
         VALUES('obl_test_01', 'intent:change_test_01', 'high', '[\"claim:zero-write\"]', 'open', '2026-12-15T00:00:00Z', '2026-12-15T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO claims(id, subject, kind, provenance, created_at)
         VALUES('claim:db_read_only', 'PRAGMA query_only enforced', 'invariant', 'test', '2026-12-15T00:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds)
         VALUES('pe_01', 'claim:db_read_only', '2026-12-15T00:01:00Z', 'cargo-test', 'pass', 3600)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO knowledge(id, title, content, provenance, claim_id, merge_key, status, created_at, dir_path, scope)
         VALUES('kn_01', 'Zero-write WAL snapshot pattern', 'Copy db+wal to tempdir before query_only read.', 'test', 'claim:db_read_only', 'mk_01', 'active', '2026-12-15T00:00:00Z', '', 'repo')",
        [],
    )
    .unwrap();
    drop(conn);

    // Record structured material decision with ADR rejected alternatives + lesson -> regression_task closure
    let store = Store {
        kind: StoreKind::Repo,
        root: data.clone(),
    };
    let session = start_session(
        &store,
        "cli-tool",
        "Select causal graph storage strategy",
        "Wave 2 ADR",
        "decapod",
    )
    .unwrap();
    let acct = MaterialDecisionAccount {
        schema_version: MATERIAL_DECISION_SCHEMA_VERSION.to_string(),
        concise_rationale:
            "Project over canonical SQLite WAL snapshots instead of adding a second graph database."
                .to_string(),
        alternatives_considered: vec![
            "Embedded Neo4j/sidecar graph DB".to_string(),
            "SQLite WAL snapshot projection".to_string(),
        ],
        rejected_alternatives: vec![RejectedAlternative {
            option: "Sidecar graph database daemon".to_string(),
            reason_rejected:
                "Violates INV-DAEMONLESS and introduces split-brain storage authority.".to_string(),
            falsifier: Some("Daemonless local-first invariant removed.".to_string()),
            revisit_trigger: Some("Never under local-first daemonless kernel.".to_string()),
        }],
        provenance_class: DecisionProvenanceClass::Observed,
        falsifier_or_evidence: "Zero new daemons and zero writes on query path.".to_string(),
        disposition: MaterialDecisionDisposition::Accepted,
        within_accepted_scope: true,
        reversible_within_accepted_scope: true,
        supersedes_decision_id: None,
        assumptions: vec![DecisionAssumption {
            statement: "Bounded graph snapshots stay under 2048 nodes for local repos.".to_string(),
            provenance_class: DecisionProvenanceClass::Inferred,
            verified: false,
            falsifier: "Observed node count exceeds 2048 and triggers truncation.".to_string(),
        }],
        predicted_followups: vec![
            "Benchmark multi-hop traversal on 2000-node fixtures".to_string(),
        ],
        followups_are_proposals_only: true,
    };
    record_material_decision(&store, &session.id, "language", "rust", "decapod", &acct).unwrap();
    link_lesson_to_regression_task(
        &store,
        "lesson_wal_shm_104",
        "Direct readonly SQLite open mutates shm offset 104 unless snapshotted.",
        "feat_test_00000001",
        "decapod",
    )
    .unwrap();

    (tmp, head_sha)
}

fn snapshot_tree_digests(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if rel == ".git" || rel.starts_with(".git/") {
                continue;
            }
            if path.is_dir() {
                walk(base, &path, out);
            } else if path.is_file() {
                let bytes = fs::read(&path).unwrap_or_default();
                out.insert(rel, format!("sha256:{:x}", Sha256::digest(&bytes)));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

#[test]
fn dual_hash_revision_anchor_sha1_sha256_and_unanchored_sha_rejection() {
    let sha1 = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
    let sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    let a1 = RevisionAnchor::anchored(
        "repo-1",
        sha1,
        None,
        Some("main".into()),
        Some("v1.0.0".into()),
    )
    .expect("valid SHA-1 anchor");
    assert_eq!(a1.hash_alg, Some(CommitHashAlg::Sha1));
    assert_eq!(a1.anchor_status, AnchorStatus::Anchored);
    assert!(a1.is_anchored());

    let a256 = RevisionAnchor::anchored(
        "repo-1",
        sha256,
        Some(CommitHashAlg::Sha256),
        Some("release/2".into()),
        Some("v2.0.0".into()),
    )
    .expect("valid SHA-256 anchor");
    assert_eq!(a256.hash_alg, Some(CommitHashAlg::Sha256));
    assert_eq!(a256.commit_sha.as_deref(), Some(sha256));
    assert_eq!(a256.branch.as_deref(), Some("release/2"));
    assert_eq!(a256.tag.as_deref(), Some("v2.0.0"));

    // Reject malformed, abbreviated, uppercase, all-zero, and alg-mismatched SHAs explicitly as unanchored_sha
    for bad in [
        "",
        "abc1234",
        "A1B2C3D4E5F60718293A4B5C6D7E8F9012345678",
        "0000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
    ] {
        let err = validate_commit_sha(bad, None).expect_err("malformed SHA must fail");
        assert!(
            err.to_string().contains("unanchored_sha"),
            "error for '{bad}' must explicitly report unanchored_sha, got: {err}"
        );
    }

    let mismatch = validate_commit_sha(sha1, Some(CommitHashAlg::Sha256))
        .expect_err("sha1 length with sha256 alg must fail");
    assert!(mismatch.to_string().contains("unanchored_sha"));

    // Unanchored optional SHA honesty
    let unanchored = RevisionAnchor::from_optional_sha(
        "repo-1",
        None,
        None,
        Some("main".into()),
        None,
        true,
        "runtime alert omitted commit metadata",
    )
    .expect("explicit unanchored");
    assert_eq!(unanchored.anchor_status, AnchorStatus::UnanchoredSha);
    assert!(!unanchored.is_anchored());
    assert!(unanchored.commit_sha.is_none());
}

#[test]
fn taxonomy_covers_all_entities_and_six_strata_with_bitemporal_facets() {
    assert_eq!(CausalStratum::ALL.len(), 6);
    assert!(SemanticEntityKind::CAUSAL_TAXONOMY.len() >= 22);

    // Every single one of the 6 strata has >= 3 canonical entities
    let mut per_stratum: BTreeMap<CausalStratum, usize> = BTreeMap::new();
    for kind in SemanticEntityKind::CAUSAL_TAXONOMY {
        *per_stratum.entry(kind.stratum()).or_insert(0) += 1;
        assert_eq!(
            SemanticEntityKind::from_str_loose(kind.as_str()),
            Some(kind),
            "roundtrip parse failed for {}",
            kind.as_str()
        );
    }
    for stratum in CausalStratum::ALL {
        assert!(
            per_stratum.get(&stratum).copied().unwrap_or(0) >= 3,
            "stratum {:?} must contain at least 3 entity kinds",
            stratum
        );
    }

    // Aliases resolve deterministically
    assert_eq!(
        SemanticEntityKind::from_str_loose("symbol"),
        Some(SemanticEntityKind::Component)
    );
    assert_eq!(
        SemanticEntityKind::from_str_loose("eval_run"),
        Some(SemanticEntityKind::ProofEvent)
    );
    assert_eq!(
        SemanticEntityKind::from_str_loose("postmortem"),
        Some(SemanticEntityKind::Incident)
    );

    // New RelationshipBasis variants exist and are referenced in descriptors
    let descs = semantic_relation_descriptors();
    assert!(
        descs
            .iter()
            .any(|d| d.relationship_basis == RelationshipBasis::CryptographicBinding)
    );
    assert!(
        descs
            .iter()
            .any(|d| d.relationship_basis == RelationshipBasis::ExternalObservation)
    );
    assert!(lookup_relation_descriptor("lesson_regression_task_closure").is_some());

    let tf = TemporalFacets::observed_now("2026-12-15T00:00:00Z", "2026-12-15T00:00:01Z");
    assert_eq!(tf.observed_at.as_deref(), Some("2026-12-15T00:00:00Z"));
    assert_eq!(tf.recorded_at.as_deref(), Some("2026-12-15T00:00:01Z"));
}

#[test]
fn observation_ingest_seam_enforces_security_authority_externalization_ttl_and_unanchored_honesty()
{
    let (tmp, head_sha) = init_test_repo();
    let root = tmp.path();
    let data = root.join(".decapod/data");

    // 1. Reject grants_readiness = true fail-closed
    let mut bad_auth = ExternalObservationIngestInput {
        schema_version: "decapod.observation.ingest.v1".into(),
        extension_id: "ext.ci.test".into(),
        subject_key: "run-1".into(),
        domain: "ci".into(),
        entity_kind: "ci_run".into(),
        commit_sha: Some(head_sha.clone()),
        hash_alg: Some("sha1".into()),
        branch: Some("main".into()),
        tag: Some("v0.1.0-test".into()),
        valid_from: None,
        valid_until: None,
        observed_at: Some("2026-12-15T01:00:00Z".into()),
        fresh_until: None,
        expires_at: None,
        ttl_seconds: Some(3600),
        grants_readiness: true,
        payload: json!({"status": "passed", "title": "CI build #1"}),
    };
    let auth_err = ingest_external_observation(root, &data, &bad_auth, "agent-a")
        .expect_err("grants_readiness=true must be rejected");
    assert!(
        auth_err
            .to_string()
            .contains("OBSERVATION_AUTHORITY_VIOLATION")
    );

    // 2. Reject raw secrets/credentials fail-closed
    bad_auth.grants_readiness = false;
    bad_auth.payload =
        json!({"status": "passed", "token": "ghp_1234567890abcdefghijklmnopqrstuvwxyz"});
    let secret_err = ingest_external_observation(root, &data, &bad_auth, "agent-a")
        .expect_err("raw secret must fail closed");
    assert!(
        secret_err
            .to_string()
            .contains("OBSERVATION_SECRET_DETECTED")
    );

    // 3. Reject out-of-bounds TTL
    bad_auth.payload = json!({"status": "passed", "title": "CI build #1"});
    bad_auth.ttl_seconds = Some(99_999_999);
    let ttl_err = ingest_external_observation(root, &data, &bad_auth, "agent-a")
        .expect_err("oversized TTL must fail");
    assert!(
        ttl_err
            .to_string()
            .contains("OBSERVATION_TTL_OUT_OF_BOUNDS")
    );

    // 4. Reject malformed commit_sha explicitly as unanchored_sha
    bad_auth.ttl_seconds = Some(3600);
    bad_auth.commit_sha = Some("not-a-valid-sha".into());
    let sha_err = ingest_external_observation(root, &data, &bad_auth, "agent-a")
        .expect_err("malformed SHA must fail");
    assert!(sha_err.to_string().contains("unanchored_sha"));

    // 5. Valid anchored ingest + idempotent replay on (extension_id, subject_key)
    bad_auth.commit_sha = Some(head_sha.clone());
    let r1 = ingest_external_observation(root, &data, &bad_auth, "agent-a").expect("valid ingest");
    assert!(!r1.grants_readiness);
    assert!(!r1.network_egress_performed);
    assert!(!r1.deduplicated_replay);
    assert!(!r1.externalized_to_storage_components);
    assert_eq!(r1.revision_anchor.anchor_status, AnchorStatus::Anchored);

    let r2 =
        ingest_external_observation(root, &data, &bad_auth, "agent-a").expect("idempotent replay");
    assert!(r2.deduplicated_replay);
    assert_eq!(r1.observation_id, r2.observation_id);

    // 6. Large payload (> 4 KiB) automatically externalizes into storage_components
    let large_notes = "x".repeat(5_000);
    let large_obs = ExternalObservationIngestInput {
        schema_version: "decapod.observation.ingest.v1".into(),
        extension_id: "ext.sbom.test".into(),
        subject_key: "sbom-head".into(),
        domain: "provenance".into(),
        entity_kind: "build_artifact".into(),
        commit_sha: Some(head_sha.clone()),
        hash_alg: None,
        branch: Some("main".into()),
        tag: None,
        valid_from: None,
        valid_until: None,
        observed_at: Some("2026-12-15T01:02:00Z".into()),
        fresh_until: None,
        expires_at: None,
        ttl_seconds: Some(86_400),
        grants_readiness: false,
        payload: json!({"status": "verified", "title": "SBOM cyclonedx", "notes": large_notes}),
    };
    let r_large = ingest_external_observation(root, &data, &large_obs, "agent-a")
        .expect("large payload externalized");
    assert!(r_large.externalized_to_storage_components);

    // 7. Unanchored runtime signal surfaces explicit unanchored_sha without fabricating a commit
    let unanchored_obs = ExternalObservationIngestInput {
        schema_version: "decapod.observation.ingest.v1".into(),
        extension_id: "ext.alerts.test".into(),
        subject_key: "slo-alert-99".into(),
        domain: "runtime".into(),
        entity_kind: "runtime_signal".into(),
        commit_sha: None,
        hash_alg: None,
        branch: None,
        tag: None,
        valid_from: None,
        valid_until: None,
        observed_at: Some("2026-12-15T01:05:00Z".into()),
        fresh_until: None,
        expires_at: None,
        ttl_seconds: Some(3600),
        grants_readiness: false,
        payload: json!({"status": "firing", "title": "p99 latency spike", "environment": "prod"}),
    };
    let r_unanch = ingest_external_observation(root, &data, &unanchored_obs, "agent-a")
        .expect("unanchored runtime signal");
    assert_eq!(
        r_unanch.revision_anchor.anchor_status,
        AnchorStatus::UnanchoredSha
    );
    assert!(r_unanch.revision_anchor.commit_sha.is_none());

    // 8. Verify SQLite DDL CHECK(grants_readiness = 0) rejects direct SQL bypass on BOTH tables!
    let conn = Connection::open(data.join(schemas::LOCAL_DB_NAME)).unwrap();
    ensure_causal_graph_tables(&conn).unwrap();
    let ddl_err_obs = conn.execute(
        "INSERT INTO external_observations (
            observation_id, repo_id, extension_id, subject_key, domain, entity_kind,
            schema_version, anchor_status, observed_at, recorded_at, content_sha256,
            payload_bytes, grants_readiness
        ) VALUES ('bad1', 'r', 'e', 's', 'd', 'ci_run', 'v1', 'unanchored_sha', 't', 't', 'h', 2, 1)",
        [],
    );
    assert!(
        ddl_err_obs.is_err(),
        "SQLite DDL CHECK(grants_readiness = 0) MUST reject grants_readiness = 1 on external_observations"
    );

    let ddl_err_edge = conn.execute(
        "INSERT INTO causal_edges (
            edge_id, repo_id, from_kind, from_id, to_kind, to_id, edge_kind,
            relationship_basis, observed_at, recorded_at, grants_readiness
        ) VALUES ('bad_e1', 'r', 'task', 't1', 'intent', 'i1', 'derived_from', 'validated_ref', 't', 't', 1)",
        [],
    );
    assert!(
        ddl_err_edge.is_err(),
        "SQLite DDL CHECK(grants_readiness = 0) MUST reject grants_readiness = 1 on causal_edges"
    );
    drop(conn);

    // 9. Rebuildable causal_edges projection succeeds and preserves grants_readiness = 0
    let rebuilt = rebuild_causal_edges_projection(root, &data).expect("rebuild causal_edges");
    assert!(rebuilt > 0);
}

#[test]
fn causal_graph_and_all_five_inquisitions_cover_honesty_abstention_and_first_broken_link() {
    let (tmp, head_sha) = init_test_repo();
    let root = tmp.path();
    let data = root.join(".decapod/data");

    // First verify impact BEFORE any external structural observations -> STRUCTURAL_OBSERVATION_ABSENT & unmapped paths
    let (imp_rcpt_before, imp_before) = run_impact_inquisition(
        root,
        &ImpactInquisitionQuery {
            targets: vec!["src/unmapped_novel_module.rs".to_string()],
            max_hops: 2,
            ..Default::default()
        },
    )
    .expect("impact before observations");
    assert!(!imp_rcpt_before.grants_current_readiness);
    assert!(!imp_before.zero_impact_proven);
    assert!(!imp_before.structural_observation_present);
    assert!(
        imp_before
            .unmapped_changed_paths
            .contains(&"src/unmapped_novel_module.rs".to_string())
    );
    assert!(
        imp_rcpt_before
            .blind_spots
            .iter()
            .any(|b| b.code == "STRUCTURAL_OBSERVATION_ABSENT")
    );

    // Verify delivery_chain pins first_broken_link = link 6 (CiProvenance missing) when links 1..5 are intact
    let (dc_rcpt_partial, dc_partial) =
        run_delivery_chain_inquisition(root, &DeliveryChainInquisitionQuery::default())
            .expect("delivery chain partial");
    assert!(!dc_rcpt_partial.grants_current_readiness);
    assert!(!dc_partial.chain_intact);
    assert_eq!(dc_partial.total_links, 8);
    let pin = dc_partial
        .first_broken_link
        .as_ref()
        .expect("must pin first broken link");
    assert_eq!(pin.link_index, 6);
    assert_eq!(pin.link_kind, DeliveryLinkKind::CiProvenance);
    assert_eq!(pin.status, DeliveryLinkStatus::Missing);

    // Now ingest anchored CI, IaC (clean), and Deployed Rollout (healthy) -> full 8-link intact chain!
    for (ext, key, domain, kind, status, extra) in [
        ("ext.ci", "ci-head", "ci", "ci_run", "passed", json!({})),
        (
            "ext.iac",
            "stack-prod",
            "infra",
            "iac_unit",
            "clean",
            json!({"environment": "prod", "affected_paths": ["src/lib.rs"]}),
        ),
        (
            "ext.deploy",
            "rollout-prod-1",
            "delivery",
            "rollout",
            "healthy",
            json!({"environment": "prod"}),
        ),
    ] {
        let mut payload = extra;
        payload["status"] = json!(status);
        payload["title"] = json!(format!("{domain}:{key}"));
        ingest_external_observation(
            root,
            &data,
            &ExternalObservationIngestInput {
                schema_version: "decapod.observation.ingest.v1".into(),
                extension_id: ext.into(),
                subject_key: key.into(),
                domain: domain.into(),
                entity_kind: kind.into(),
                commit_sha: Some(head_sha.clone()),
                hash_alg: Some("sha1".into()),
                branch: Some("main".into()),
                tag: Some("v0.1.0-test".into()),
                valid_from: None,
                valid_until: None,
                observed_at: Some("2026-12-15T02:00:00Z".into()),
                fresh_until: None,
                expires_at: None,
                ttl_seconds: Some(3600),
                grants_readiness: false,
                payload,
            },
            "agent-a",
        )
        .unwrap();
    }

    // Graph now covers all 6 strata deterministically with grants_current_readiness == false!
    let (_s1, g1) = project_causal_graph_readonly(root, &CausalGraphQuery::default()).unwrap();
    let (_s2, g2) = project_causal_graph_readonly(root, &CausalGraphQuery::default()).unwrap();
    assert_eq!(g1.schema_version, CAUSAL_GRAPH_SCHEMA_VERSION);
    assert_eq!(g1.graph_digest, g2.graph_digest);
    assert!(!g1.grants_current_readiness);
    assert!(g1.nodes.iter().all(|n| !n.grants_current_readiness));
    assert!(g1.edges.iter().all(|e| !e.grants_current_readiness));
    for stratum in CausalStratum::ALL {
        assert!(
            g1.stratum_counts
                .get(stratum.as_str())
                .copied()
                .unwrap_or(0)
                > 0,
            "stratum {} should be populated",
            stratum.as_str()
        );
    }

    // Full 8-link delivery chain is now intact!
    let (_dc_rcpt_full, dc_full) =
        run_delivery_chain_inquisition(root, &DeliveryChainInquisitionQuery::default()).unwrap();
    assert!(dc_full.chain_intact);
    assert_eq!(dc_full.verified_links, 8);
    assert_eq!(dc_full.broken_links, 0);
    assert!(dc_full.first_broken_link.is_none());
    assert!(dc_full.synthetic_percentages_omitted);

    // Coverage inquisition: exact integer denominators, ZERO synthetic percentages!
    let (_cov_rcpt, cov_res) =
        run_coverage_inquisition(root, &CoverageInquisitionQuery::default()).unwrap();
    assert!(cov_res.synthetic_percentages_omitted);
    assert!(cov_res.denominators.observed > 0);
    let cov_val = serde_json::to_value(&cov_res).unwrap();
    fn assert_no_synthetic_percentage_keys(v: &Value) {
        if let Some(map) = v.as_object() {
            for (k, child) in map {
                if k != "synthetic_percentages_omitted" {
                    assert!(
                        !k.contains("percent") && !k.contains("pct") && !k.contains("ratio"),
                        "unexpected synthetic percentage/ratio key: {k}"
                    );
                }
                assert_no_synthetic_percentage_keys(child);
            }
        } else if let Some(arr) = v.as_array() {
            for child in arr {
                assert_no_synthetic_percentage_keys(child);
            }
        }
    }
    assert_no_synthetic_percentage_keys(&cov_val);
    assert!(
        cov_val["denominators"]
            .as_object()
            .unwrap()
            .values()
            .all(|v| v.is_u64()),
        "all coverage denominators must be exact unsigned integers"
    );

    // Coverage with unmatched scope_paths -> observed == 0 -> abstains honestly rather than 0% or 100%
    let (cov_zero_rcpt, cov_zero) = run_coverage_inquisition(
        root,
        &CoverageInquisitionQuery {
            scope_paths: vec!["nonexistent/scope/path.rs".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(cov_zero.denominators.observed, 0);
    assert!(
        cov_zero_rcpt
            .abstentions
            .iter()
            .any(|a| a.code == "COVERAGE_DENOMINATOR_ZERO_OR_UNOBSERVED")
    );

    // Root-cause inquisition: contradictory & competing hypotheses MUST abstain as CauseUnknown
    let (rc_rcpt, rc_res) = run_root_cause_inquisition(
        root,
        &RootCauseInquisitionQuery {
            failure_subject: Some("checkout-api".into()),
            baseline_epoch: Some(1_000),
            failure_epoch: Some(2_000),
            evaluation_now_epoch: Some(2_100),
            claimed_scope: SdlcAttributionScope::Service,
            claimed_metric: SdlcAttributionMetric::ErrorRate,
            candidate_hypotheses: vec![
                CandidateHypothesisInput {
                    hypothesis_id: "h1".into(),
                    cause_key: "commit:bad_1".into(),
                    entity_ref: "commit:bad_1".into(),
                    category: HypothesisCategory::CommitChange,
                    summary: "Commit changed retry timeout".into(),
                    cause_epoch: 1_500,
                    scope: SdlcAttributionScope::Service,
                    metric: SdlcAttributionMetric::ErrorRate,
                    supporting_evidence_refs: vec!["trace:err-500".into()],
                    contradicting_evidence_refs: vec![],
                    independently_verified: true,
                    warrants: vec![],
                },
                CandidateHypothesisInput {
                    hypothesis_id: "h2".into(),
                    cause_key: "rollout:canary_2".into(),
                    entity_ref: "rollout:canary_2".into(),
                    category: HypothesisCategory::RolloutOrFlagChange,
                    summary: "Feature flag enabled simultaneously".into(),
                    cause_epoch: 1_510,
                    scope: SdlcAttributionScope::Service,
                    metric: SdlcAttributionMetric::ErrorRate,
                    supporting_evidence_refs: vec!["flag:audit-2".into()],
                    contradicting_evidence_refs: vec![],
                    independently_verified: true,
                    warrants: vec![],
                },
            ],
            counterevidence: vec![CounterevidenceInputSpec {
                counterevidence_id: "ce-1".into(),
                refutes_cause_key: "commit:bad_1".into(),
                observed_at_epoch: 2_050,
                receipt_ref: "rollback:proof-1".into(),
                summary: "Reverting commit:bad_1 did not stop error spike".into(),
            }],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!rc_rcpt.grants_current_readiness);
    assert_eq!(rc_res.overall_verdict, AttributionVerdictKind::CauseUnknown);
    assert!(rc_res.cause_unknown_abstained);
    assert!(
        rc_rcpt
            .abstentions
            .iter()
            .any(|a| a.code == "CAUSE_UNKNOWN")
    );
    assert!(
        rc_res
            .retracted_cause_keys
            .contains(&"commit:bad_1".to_string())
    );

    // Direct generalized SDLC causal attribution invariants: temporal violation & metric conflation
    let temporal_verdict = evaluate_sdlc_causal_attribution(&SdlcCausalAttributionRequest {
        claim_id: "c_temp".into(),
        cause_key: "deploy_late".into(),
        evaluation_now_epoch: 3_000,
        cause: SdlcCausalEventRef {
            event_id: "ev_c".into(),
            subject_id: "svc-a".into(),
            scope: SdlcAttributionScope::Service,
            metric: SdlcAttributionMetric::ErrorRate,
            window: ObservationWindow::point(2_500),
            timestamp_provenance: TimestampProvenance::SourceVerified,
            verified_source_epoch: Some(2_500),
        },
        effect: SdlcCausalEventRef {
            event_id: "ev_e".into(),
            subject_id: "svc-a".into(),
            scope: SdlcAttributionScope::Service,
            metric: SdlcAttributionMetric::ErrorRate,
            window: ObservationWindow::point(2_000),
            timestamp_provenance: TimestampProvenance::CanonicalObserved,
            verified_source_epoch: Some(2_000),
        },
        claimed_conclusion_scope: SdlcAttributionScope::Service,
        claimed_conclusion_metric: SdlcAttributionMetric::ErrorRate,
        warrants: vec![SdlcCausalWarrant {
            warrant_id: "w1".into(),
            kind: WarrantKind::DirectObservation,
            receipt_ref: "rcpt:1".into(),
            observed_at_epoch: 2_600,
            fresh_until_epoch: 4_000,
            subject_id: Some("svc-a".into()),
            scope: SdlcAttributionScope::Service,
            metric: SdlcAttributionMetric::ErrorRate,
            independently_verified: true,
            retroactive_applies_back_to_epoch: None,
            summary: "late deploy".into(),
        }],
        competing_explanations: vec![],
        missing_observations: vec![],
        superseded_causes: Default::default(),
    });
    assert_eq!(
        temporal_verdict.verdict,
        AttributionVerdictKind::RefutedTemporalViolation
    );
    assert!(
        temporal_verdict
            .findings
            .contains(&CausalFindingCode::LaterCauseCannotExplainEarlierEffect)
    );

    // Handoff inquisition: zero-transcript PortableContextBundle v2 with rejected alternatives & lesson closures
    let (h_rcpt, h_res) =
        run_handoff_inquisition(root, &HandoffInquisitionQuery::default()).unwrap();
    assert!(!h_rcpt.grants_current_readiness);
    assert_eq!(
        h_res.bundle.schema_version,
        "decapod.portable-context-bundle.v2"
    );
    assert!(!h_res.bundle.transcript_included);
    assert!(!h_res.bundle.grants_current_readiness);
    assert_eq!(
        h_res.bundle.revision_anchor.commit_sha.as_deref(),
        Some(head_sha.as_str())
    );
    assert!(!h_res.bundle.rejected_alternatives.is_empty());
    assert!(!h_res.bundle.unresolved_assumptions.is_empty());
    assert!(!h_res.bundle.lesson_regression_closures.is_empty());
    assert!(!h_res.bundle.verified_claims.is_empty());
    assert!(!h_res.bundle.open_obligations.is_empty());
    assert!(!h_res.bundle.bundle_hash.is_empty());
}

#[test]
fn linked_checkout_uses_shared_custody_even_with_a_local_event_database() {
    let (repo, _) = init_test_repo();
    let root = repo.path();
    let parent = TempDir::new().unwrap();
    let checkout = parent.path().join("successor");
    git(
        root,
        &[
            "worktree",
            "add",
            "--detach",
            checkout.to_str().unwrap(),
            "HEAD",
        ],
    );
    fs::copy(
        root.join(".decapod/governance.json"),
        checkout.join(".decapod/governance.json"),
    )
    .unwrap();
    let local_data = checkout.join(".decapod/data");
    fs::create_dir_all(&local_data).unwrap();
    let local = Connection::open(local_data.join(schemas::LOCAL_DB_NAME)).unwrap();
    local
        .execute("CREATE TABLE events (seq INTEGER)", [])
        .unwrap();
    drop(local);

    let conn = Connection::open(root.join(".decapod/data").join(schemas::LOCAL_DB_NAME)).unwrap();
    conn.execute_batch(r#"
        INSERT INTO tasks(id, hash, title, status, owner, assigned_to, created_at, updated_at, dir_path, scope)
        SELECT 'feat_test_00000002','02test','Allow writes','open','agent-b','agent-b',created_at,updated_at,'','src/main.rs'
        FROM tasks WHERE id='feat_test_00000001';
        INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)
        SELECT 'obl_test_02','intent:write','low','["claim:write"]','open',created_at,updated_at
        FROM obligations WHERE id='obl_test_01';
        INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)
        SELECT 'shared','intent:common','low','["claim:build"]','open',created_at,updated_at
        FROM obligations WHERE id='obl_test_01';
        INSERT INTO obligation_edges(edge_id, from_id, to_id, kind, created_at)
        SELECT id,id,'shared','depends_on',created_at FROM obligations WHERE id IN ('obl_test_01','obl_test_02');
    "#).unwrap();
    drop(conn);
    let path = checkout.join(".decapod/governance.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut second = document["intents"]["intent:change_test_01"].clone();
    second["id"] = json!("intent:write");
    second["raw_intent"] = json!("Write the output.");
    second["refined_intent"] = json!("Write the output.");
    document["intents"]["intent:write"] = second;
    document["sections"]["plan"]["todo_ids"] = json!(["feat_test_00000002"]);
    let mut trajectory = document["sections"]["trajectory"].clone();
    trajectory["task_id"] = json!("feat_test_00000002");
    trajectory["intent_id"] = json!("intent:write");
    trajectory["original_intent"] = json!("Write the output.");
    trajectory["derived_intent"] = json!("Write the output.");
    trajectory["custody"]["intents"] = document["intents"].clone();
    let adopted: decapod::core::trajectory::TrajectoryArtifact =
        serde_json::from_value(trajectory.clone()).unwrap();
    trajectory["artifact_hash"] = json!(adopted.computed_hash_hex().unwrap());
    trajectory["custody"]
        .as_object_mut()
        .unwrap()
        .remove("intents");
    document["sections"]["trajectory"] = trajectory;
    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();

    for (workspace, task, other, owner, check) in [
        (
            root,
            "feat_test_00000001",
            "feat_test_00000002",
            "agent-a",
            "claim:zero-write",
        ),
        (
            checkout.as_path(),
            "feat_test_00000002",
            "feat_test_00000001",
            "agent-b",
            "claim:write",
        ),
    ] {
        let query = |id: &str| HandoffInquisitionQuery {
            task_id: Some(id.to_owned()),
            ..Default::default()
        };
        let (receipt, result) = run_handoff_inquisition(workspace, &query(task)).unwrap();
        assert!(!receipt.grants_current_readiness);
        assert_eq!(result.bundle.active_custody.len(), 1);
        assert_eq!(result.bundle.active_custody[0].owner, owner);
        let checks = &result.bundle.open_obligations;
        assert_eq!(checks.len(), 2);
        assert!(checks.iter().any(|item| item.detail.contains(check)));
        assert!(
            checks
                .iter()
                .any(|item| item.detail.starts_with("Shared prerequisite:")
                    && item.detail.contains("claim:build"))
        );
        let (gap, cross) = run_handoff_inquisition(workspace, &query(other)).unwrap();
        assert!(cross.bundle.converged_intent.intent_id.is_none());
        assert!(cross.bundle.open_obligations.is_empty());
        assert!(
            gap.blind_spots
                .iter()
                .any(|gap| gap.code == "HANDOFF_TASK_INTENT_UNAVAILABLE")
        );
    }
}

#[test]
fn handoff_keeps_the_requested_tasks_intent_and_obligation() {
    let (repo, _) = init_test_repo();
    let root = repo.path();
    let path = root.join(".decapod/governance.json");
    let baseline: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    {
        let conn =
            Connection::open(root.join(".decapod/data").join(schemas::LOCAL_DB_NAME)).unwrap();
        conn.execute(
            "INSERT INTO obligations(id, intent_ref, risk_tier, required_proofs, status, created_at, updated_at)
             VALUES('obl_unrelated', 'intent:aaa', 'low', '[]', 'open', '2026-12-15T00:00:00Z', '2026-12-15T00:00:00Z')",
            [],
        )
        .unwrap();
    }

    for unrelated_id in ["intent:aaa", "intent:zzz"] {
        Connection::open(root.join(".decapod/data").join(schemas::LOCAL_DB_NAME))
            .unwrap()
            .execute(
                "UPDATE obligations SET intent_ref=?1 WHERE id='obl_unrelated'",
                [unrelated_id],
            )
            .unwrap();
        let mut document = baseline.clone();
        let mut unrelated = document["intents"]["intent:change_test_01"].clone();
        unrelated["id"] = json!(unrelated_id);
        unrelated["raw_intent"] = json!("An unrelated rule");
        unrelated["refined_intent"] = json!("An unrelated rule");
        document["intents"][unrelated_id] = unrelated;
        let mut trajectory = document["sections"]["trajectory"].clone();
        trajectory["custody"]["intents"] = document["intents"].clone();
        let trajectory: decapod::core::trajectory::TrajectoryArtifact =
            serde_json::from_value(trajectory).unwrap();
        document["sections"]["trajectory"]["artifact_hash"] =
            json!(trajectory.computed_hash_hex().unwrap());
        // Reverse the serialized members too, even when serde_json sorts object keys.
        let encoded = serde_json::to_string(&document).unwrap();
        let intents = document["intents"].as_object().unwrap();
        let reversed = intents
            .iter()
            .rev()
            .map(|(id, value)| format!(r#""{id}":{value}"#))
            .collect::<Vec<_>>()
            .join(",");
        let alternate = encoded.replacen(
            &document["intents"].to_string(),
            &format!("{{{reversed}}}"),
            1,
        );
        assert_ne!(encoded, alternate);
        for contents in [encoded, alternate] {
            fs::write(&path, contents).unwrap();

            let (_, observed) = run_handoff_inquisition(
                root,
                &HandoffInquisitionQuery {
                    task_id: Some("feat_test_00000001".into()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                observed.bundle.converged_intent.intent_id.as_deref(),
                Some("intent:change_test_01")
            );
            let (_, graph) =
                project_causal_graph_readonly(root, &CausalGraphQuery::default()).unwrap();
            for evidence in ["task:feat_test_00000001", "obligation:obl_test_01"] {
                let edge = graph
                    .edges
                    .iter()
                    .find(|edge| edge.evidence_ref.as_deref() == Some(evidence))
                    .unwrap();
                assert!(edge.to_node_id.ends_with(":intent:change_test_01"));
            }
            let other = graph
                .edges
                .iter()
                .find(|edge| edge.evidence_ref.as_deref() == Some("obligation:obl_unrelated"))
                .unwrap();
            assert!(other.to_node_id.ends_with(unrelated_id));
            assert_eq!(observed.bundle.open_obligations.len(), 1);
            assert!(
                observed.bundle.open_obligations[0]
                    .detail
                    .contains("claim:zero-write")
            );
            assert_eq!(
                observed.bundle.open_obligations[0].obligation_id,
                "obl_test_01"
            );
        }
    }

    let (receipt, observed) = run_handoff_inquisition(
        root,
        &HandoffInquisitionQuery {
            task_id: Some("fixture-task-absent".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(observed.bundle.converged_intent.intent_id.is_none());
    assert!(observed.bundle.open_obligations.is_empty());
    assert!(
        receipt
            .blind_spots
            .iter()
            .any(|gap| gap.code == "HANDOFF_TASK_INTENT_UNAVAILABLE")
    );
}

#[test]
fn strict_zero_write_invariance_across_cli_rpc_mcp_capabilities_and_capsule() {
    let (tmp, _head_sha) = init_test_repo();
    let root = tmp.path();

    // Capture exact pre-query filesystem SHA-256 digest map (including SQLite + WAL + governance.json)
    let before = snapshot_tree_digests(root);

    // 1. All 5 top-level CLI commands: `decapod inquisition {impact,coverage,root-cause,delivery-chain,handoff}`
    for sub in [
        "impact",
        "coverage",
        "root-cause",
        "delivery-chain",
        "handoff",
    ] {
        let out = Command::new(decapod_bin())
            .current_dir(root)
            .args(["inquisition", sub, "--format", "json"])
            .output()
            .expect("run decapod inquisition");
        assert!(
            out.status.success(),
            "decapod inquisition {sub} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
        assert_eq!(parsed["schema_version"], INQUISITION_SCHEMA_VERSION);
        assert_eq!(parsed["receipt"]["read_only"], Value::Bool(true));
        assert_eq!(
            parsed["receipt"]["grants_current_readiness"],
            Value::Bool(false)
        );
    }
    assert_eq!(
        before,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION after Step 1 (CLI decapod inquisition)"
    );

    // 2. Observe alias CLI: `decapod observe inquisition coverage` and `decapod observe graph`
    for args in [
        &["observe", "inquisition", "coverage", "--format", "json"][..],
        &["observe", "graph", "--format", "json"][..],
    ] {
        let out = Command::new(decapod_bin())
            .current_dir(root)
            .args(args)
            .output()
            .expect("run observe command");
        assert!(
            out.status.success(),
            "decapod {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(
        before,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION after Step 2 (CLI decapod observe inquisition/graph)"
    );

    // 3. All 5 read-only RPC ops + `observe.causal_graph` (with deterministic replay check!)
    for op in [
        "inquisition.impact",
        "inquisition.coverage",
        "inquisition.root_cause",
        "inquisition.delivery_chain",
        "inquisition.handoff",
        "observe.causal_graph",
    ] {
        let run1 = Command::new(decapod_bin())
            .current_dir(root)
            .args(["rpc", "--op", op, "--params", "{}"])
            .output()
            .expect("run rpc 1");
        let run2 = Command::new(decapod_bin())
            .current_dir(root)
            .args(["rpc", "--op", op, "--params", "{}"])
            .output()
            .expect("run rpc 2");
        assert!(
            run1.status.success() && run2.status.success(),
            "rpc {op} failed: {}",
            String::from_utf8_lossy(&run1.stderr)
        );
        let v1: Value = serde_json::from_slice(&run1.stdout).expect("rpc json 1");
        let v2: Value = serde_json::from_slice(&run2.stdout).expect("rpc json 2");
        assert_eq!(v1["success"], Value::Bool(true));
        if op.starts_with("inquisition.") {
            assert_eq!(
                v1["result"]["receipt"]["result_digest"], v2["result"]["receipt"]["result_digest"],
                "deterministic replay digest mismatch for {op}"
            );
            assert_eq!(
                v1["result"]["receipt"]["grants_current_readiness"],
                Value::Bool(false)
            );
        } else {
            assert_eq!(
                v1["result"]["graph_digest"], v2["result"]["graph_digest"],
                "deterministic replay graph_digest mismatch"
            );
        }
    }
    assert_eq!(
        before,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION after Step 3 (RPC inquisition.* / observe.causal_graph)"
    );

    // 4. Capabilities discovery advertises all new ops cleanly
    let caps_out = Command::new(decapod_bin())
        .current_dir(root)
        .args(["capabilities", "--format", "json"])
        .output()
        .expect("run capabilities");
    assert!(caps_out.status.success());
    let caps_text = String::from_utf8_lossy(&caps_out.stdout);
    for op in [
        "observe.causal_graph",
        "observe.ingest",
        "inquisition.impact",
        "inquisition.coverage",
        "inquisition.root_cause",
        "inquisition.delivery_chain",
        "inquisition.handoff",
    ] {
        assert!(
            caps_text.contains(op),
            "decapod capabilities --format json must advertise '{op}'"
        );
    }
    assert_eq!(
        before,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION after Step 4 (decapod capabilities --format json)"
    );

    // 5. Read-only MCP adapter calls all 5 inquisition tools cleanly in default read-only session
    let mut cfg = McpServerConfig::bounded_for_root(root);
    cfg.framing = McpFramingMode::Jsonl;
    let mut server = McpServer::new(cfg);
    let mcp_input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":{}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"decapod_inquisition_impact","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"decapod_inquisition_coverage","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"decapod_inquisition_root_cause","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"decapod_inquisition_delivery_chain","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"decapod_inquisition_handoff","arguments":{}}}"#,
        "\n",
    );
    let mut mcp_out = Vec::new();
    server
        .serve_stdio(Cursor::new(mcp_input.as_bytes()), &mut mcp_out)
        .expect("mcp serve");
    let mcp_lines: Vec<Value> = String::from_utf8(mcp_out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(mcp_lines.len(), 6);
    for resp in &mcp_lines[1..] {
        assert_eq!(resp["result"]["isError"], Value::Bool(false));
    }
    assert_eq!(
        before,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION after Step 5 (MCP decapod_inquisition_*)"
    );

    // 6. Direct dispatcher parity check + PHYSICAL ZERO-WRITE INVARIANCE PROOF across ALL inquisition & graph surfaces!
    let env = dispatch_inquisition_rpc_op(root, "inquisition.handoff", &json!({})).unwrap();
    assert!(!env.receipt.grants_current_readiness);
    assert!(env.read_only);
    assert!(!env.authoritative);

    let after_inquisitions = snapshot_tree_digests(root);
    assert_eq!(
        before, after_inquisitions,
        "ZERO-WRITE VIOLATION: read-only inquisition CLI/RPC/MCP/dispatcher execution mutated repository or SQLite files!"
    );

    // 7. Bounded inquisition embedding inside DeterministicContextCapsule
    let capsule = query_embedded_capsule_with_inquisitions(
        root,
        "causal graph",
        "interfaces",
        Some("feat_test_00000001"),
        None,
        2,
        CapsulePolicyBinding::default(),
        &[
            InquisitionQuerySpec {
                kind: InquisitionKind::Coverage,
                params: json!({}),
            },
            InquisitionQuerySpec {
                kind: InquisitionKind::DeliveryChain,
                params: json!({}),
            },
        ],
    )
    .expect("capsule with embedded inquisitions");
    let embedded = capsule.inquisition_results.expect("embedded results");
    assert_eq!(embedded.len(), 2);
    assert!(!embedded[0].receipt.grants_current_readiness);
    assert!(!embedded[1].receipt.grants_current_readiness);

    // Re-verify embedded inquisition batch execution itself adds zero writes
    let after_capsule = snapshot_tree_digests(root);
    let _batch = decapod::core::inquisition::execute_bounded_inquisition_batch(
        root,
        &[
            InquisitionQuerySpec {
                kind: InquisitionKind::Impact,
                params: json!({}),
            },
            InquisitionQuerySpec {
                kind: InquisitionKind::RootCause,
                params: json!({}),
            },
        ],
    )
    .expect("bounded batch");
    assert_eq!(
        after_capsule,
        snapshot_tree_digests(root),
        "ZERO-WRITE VIOLATION: execute_bounded_inquisition_batch mutated repository or SQLite files!"
    );
}
