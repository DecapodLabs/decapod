#![cfg(feature = "legacy-bundled-plugins")]
//! Epistemic authority, 4 temporal axes, cycle-bounded dependency invalidation,
//! pre-ranking auth/conflict under tiny budgets, and migration/rebuild/rollback parity
//! (`DecapodLabs/decapod#2626`).

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::ambient_learning::{
    self, AmbientResolveRequest, BoundPromotionRequest, DurableLessonCapture,
};
use decapod::plugins::knowledge::{self, AddKnowledgeParams, KnowledgeConflictPolicy};
use decapod::plugins::memoria_bridge::{self, EpistemicClass, RepoMemoriaStore};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo() -> (TempDir, Store, RepoMemoriaStore) {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["config", "user.name", "Decapod Test"]);
    git(dir.path(), &["config", "user.email", "test@decapod.local"]);
    fs::write(dir.path().join("README.md"), "# Epistemic Fixture\n").unwrap();
    git(dir.path(), &["add", "README.md"]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);

    let data_root = dir.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    let mem = RepoMemoriaStore::open_project(dir.path()).unwrap();
    memoria_bridge::activate_fresh_repo_memoria(&mem, false).unwrap();
    (dir, store, mem)
}

#[test]
fn eight_epistemic_classes_and_promotion_firewall() {
    let (dir, store, mem) = init_repo();

    // Direct capture supports the 6 non-promoted classes, and REFUSES ApprovedConvention / BindingPolicy!
    for (idx, cls) in [
        EpistemicClass::Observation,
        EpistemicClass::Inference,
        EpistemicClass::Unknown,
        EpistemicClass::DisputedClaim,
        EpistemicClass::OneOffCorrection,
        EpistemicClass::CandidateLesson,
    ]
    .into_iter()
    .enumerate()
    {
        let cap = DurableLessonCapture {
            id: Some(format!("K_CLS_{idx}")),
            title: format!("Class {}", cls.as_str()),
            content: format!("Body for epistemic class {}", cls.as_str()),
            symptom: "epistemic test".into(),
            applicable_scope: "repo".into(),
            excluded_scopes: vec![],
            provenance: "file:README.md".into(),
            epistemic_class: cls,
            author: "agent-1".into(),
            source_revision: None,
            dependency_conditions: vec![],
            depends_on_ids: vec![],
            proof_ref: None,
            event_time: None,
            decision_effective_at: None,
            expires_ts: None,
            merge_key: None,
            rationale: None,
            rejected_alternatives: vec![],
            assumptions: vec![],
            reconsider_if: vec![],
            restricted: false,
        };
        ambient_learning::capture_durable_lesson(dir.path(), &store, &cap).unwrap();
    }

    for forbidden in [
        EpistemicClass::ApprovedConvention,
        EpistemicClass::BindingPolicy,
    ] {
        let cap = DurableLessonCapture {
            id: Some("K_SELF_MINT".into()),
            title: "Self-minted policy".into(),
            content: "Must be rejected".into(),
            symptom: "self mint".into(),
            applicable_scope: "repo".into(),
            excluded_scopes: vec![],
            provenance: "file:README.md".into(),
            epistemic_class: forbidden,
            author: "agent-1".into(),
            source_revision: None,
            dependency_conditions: vec![],
            depends_on_ids: vec![],
            proof_ref: None,
            event_time: None,
            decision_effective_at: None,
            expires_ts: None,
            merge_key: None,
            rationale: None,
            rejected_alternatives: vec![],
            assumptions: vec![],
            reconsider_if: vec![],
            restricted: false,
        };
        let err = ambient_learning::capture_durable_lesson(dir.path(), &store, &cap)
            .unwrap_err()
            .to_string();
        assert!(err.contains("PROMOTION_REQUIRED_FOR_AUTHORITY"));
    }

    // Exact-bound promotion firewall on K_CLS_5 (CandidateLesson -> ApprovedConvention -> BindingPolicy)
    let body_sha = format!(
        "sha256:{:x}",
        Sha256::digest(b"Body for epistemic class candidate_lesson")
    );

    // Self-approval rejected
    let self_err = ambient_learning::admit_bound_promotion(
        dir.path(),
        &store,
        &BoundPromotionRequest {
            entry_id: "K_CLS_5".into(),
            target_class: EpistemicClass::ApprovedConvention,
            expected_content_sha256: body_sha.clone(),
            expected_scope: "repo".into(),
            policy_version: "v1".into(),
            expected_policy_version: "v1".into(),
            approval_expires_epoch: 2_000_000_000,
            now_epoch: 1_797_820_000,
            approved_by: "agent-1".into(),
            actor: "agent-1".into(),
            evidence_refs: vec!["proof:1".into()],
            reason: "self approve".into(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(self_err.contains("PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED"));

    // Content drift rejected
    let drift_err = ambient_learning::admit_bound_promotion(
        dir.path(),
        &store,
        &BoundPromotionRequest {
            entry_id: "K_CLS_5".into(),
            target_class: EpistemicClass::ApprovedConvention,
            expected_content_sha256: "sha256:wrong".into(),
            expected_scope: "repo".into(),
            policy_version: "v1".into(),
            expected_policy_version: "v1".into(),
            approval_expires_epoch: 2_000_000_000,
            now_epoch: 1_797_820_000,
            approved_by: "human-maintainer".into(),
            actor: "agent-1".into(),
            evidence_refs: vec!["proof:1".into()],
            reason: "drifted".into(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(drift_err.contains("STALE_APPROVAL_CONTENT_DRIFT"));

    // Valid bound promotion succeeds and elevates K_CLS_5 to ApprovedConvention
    ambient_learning::admit_bound_promotion(
        dir.path(),
        &store,
        &BoundPromotionRequest {
            entry_id: "K_CLS_5".into(),
            target_class: EpistemicClass::ApprovedConvention,
            expected_content_sha256: body_sha.clone(),
            expected_scope: "repo".into(),
            policy_version: "v1".into(),
            expected_policy_version: "v1".into(),
            approval_expires_epoch: 2_000_000_000,
            now_epoch: 1_797_820_000,
            approved_by: "human-maintainer".into(),
            actor: "agent-1".into(),
            evidence_refs: vec!["proof:1".into()],
            reason: "verified convention".into(),
        },
    )
    .unwrap();

    // Promote K_CLS_4 to BindingPolicy
    let body4_sha = format!(
        "sha256:{:x}",
        Sha256::digest(b"Body for epistemic class one_off_correction")
    );
    ambient_learning::admit_bound_promotion(
        dir.path(),
        &store,
        &BoundPromotionRequest {
            entry_id: "K_CLS_4".into(),
            target_class: EpistemicClass::BindingPolicy,
            expected_content_sha256: body4_sha,
            expected_scope: "repo".into(),
            policy_version: "v1".into(),
            expected_policy_version: "v1".into(),
            approval_expires_epoch: 2_000_000_000,
            now_epoch: 1_797_820_000,
            approved_by: "human-maintainer".into(),
            actor: "agent-1".into(),
            evidence_refs: vec!["proof:2".into()],
            reason: "binding policy".into(),
        },
    )
    .unwrap();

    let mat = mem.materialize_state().unwrap();
    assert_eq!(
        mat.entries["K_CLS_5"]
            .semantic
            .as_ref()
            .unwrap()
            .epistemic_class,
        EpistemicClass::ApprovedConvention
    );
    assert_eq!(
        mat.entries["K_CLS_4"]
            .semantic
            .as_ref()
            .unwrap()
            .epistemic_class,
        EpistemicClass::BindingPolicy
    );
}

#[test]
fn four_temporal_axes_and_historical_access_control() {
    let (dir, store, mem) = init_repo();

    // Entry with unknown event_time (`None`), effective at T=1797821000Z, revoked at T=1797822000Z
    let cap = DurableLessonCapture {
        id: Some("K_TEMPORAL".into()),
        title: "Temporal policy".into(),
        content: "Effective at 1797821000Z, revoked at 1797822000Z".into(),
        symptom: "temporal".into(),
        applicable_scope: "repo".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::Observation,
        author: "agent-1".into(),
        source_revision: Some("rev-1".into()),
        dependency_conditions: vec![],
        depends_on_ids: vec![],
        proof_ref: None,
        event_time: None, // Unknown date preserved as None!
        decision_effective_at: Some("1797821000Z".into()),
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec![],
        restricted: false,
    };
    ambient_learning::capture_durable_lesson(dir.path(), &store, &cap).unwrap();
    // Backdate created_at so `as_of=1797821500Z` sees it as already recorded
    let mut rec = mem.materialize_state().unwrap().entries["K_TEMPORAL"].clone();
    rec.created_at = "1797820500Z".into();
    mem.write_entry_authoritative(rec, None).unwrap();

    // Restricted entry recorded before T=1797821500Z: MUST still be hidden on historical reads!
    let restricted = DurableLessonCapture {
        id: Some("K_SECRET_HIST".into()),
        title: "Temporal restricted".into(),
        content: "Must never leak even on historical as_of reads".into(),
        symptom: "temporal".into(),
        applicable_scope: "repo".into(),
        excluded_scopes: vec![],
        provenance: "file:README.md".into(),
        epistemic_class: EpistemicClass::Observation,
        author: "agent-1".into(),
        source_revision: None,
        dependency_conditions: vec![],
        depends_on_ids: vec![],
        proof_ref: None,
        event_time: None,
        decision_effective_at: None,
        expires_ts: None,
        merge_key: None,
        rationale: None,
        rejected_alternatives: vec![],
        assumptions: vec![],
        reconsider_if: vec![],
        restricted: true,
    };
    ambient_learning::capture_durable_lesson(dir.path(), &store, &restricted).unwrap();
    let mut rrec = mem.materialize_state().unwrap().entries["K_SECRET_HIST"].clone();
    rrec.created_at = "1797820500Z".into();
    mem.write_entry_authoritative(rrec, None).unwrap();

    // Revoke K_TEMPORAL at 1797822000Z
    mem.revoke_entry_authoritative("K_TEMPORAL", "maintainer", "withdrawn", "1797822000Z")
        .unwrap();

    // Historical read at 1797821500Z (after effective, BEFORE revocation): K_TEMPORAL visible, unknown event_time preserved, K_SECRET_HIST hidden!
    let hist = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("temporal"),
            as_of: Some("1797821500Z"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hist.items.len(), 1);
    assert_eq!(hist.items[0].id, "K_TEMPORAL");
    assert_eq!(hist.items[0].event_time, None);
    let json_hist = serde_json::to_string(&hist).unwrap();
    assert!(!json_hist.contains("K_SECRET_HIST"), "hidden ID leaked!");

    // Current read (after revocation): K_TEMPORAL is revoked & excluded
    let now_pkt = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("temporal"),
            as_of: Some("1797822500Z"),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(now_pkt.items.is_empty());
}

#[test]
fn dependency_invalidation_and_cycle_bounded_traversal() {
    let (dir, store, mem) = init_repo();

    // Create a cycle: K_CYC_A -> K_CYC_B -> K_CYC_A, plus missing dep K_MISSING
    for (id, deps) in [
        (
            "K_CYC_A",
            vec!["K_CYC_B".to_string(), "K_MISSING".to_string()],
        ),
        ("K_CYC_B", vec!["K_CYC_A".to_string()]),
    ] {
        let cap = DurableLessonCapture {
            id: Some(id.into()),
            title: format!("Node {id}"),
            content: "Dependency graph node".into(),
            symptom: "graph".into(),
            applicable_scope: "repo".into(),
            excluded_scopes: vec![],
            provenance: "file:README.md".into(),
            epistemic_class: EpistemicClass::CandidateLesson,
            author: "agent-1".into(),
            source_revision: None,
            dependency_conditions: vec![],
            depends_on_ids: deps,
            proof_ref: None,
            event_time: None,
            decision_effective_at: None,
            expires_ts: None,
            merge_key: None,
            rationale: Some("Original decision rationale".into()),
            rejected_alternatives: vec!["alt-1".into()],
            assumptions: vec!["assumption-1".into()],
            reconsider_if: vec!["upstream revoked".into()],
            restricted: false,
        };
        ambient_learning::capture_durable_lesson(dir.path(), &store, &cap).unwrap();
    }

    // Revoke K_CYC_B -> K_CYC_A must be flagged dependency_stale without infinite loop or history rewrite!
    mem.revoke_entry_authoritative("K_CYC_B", "maintainer", "obsolete", "1797823000Z")
        .unwrap();

    let pkt = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("graph"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(pkt.items.len(), 1);
    let item = &pkt.items[0];
    assert_eq!(item.id, "K_CYC_A");
    assert_eq!(
        item.rationale.as_deref(),
        Some("Original decision rationale")
    );
    let dep = item.dependency_status.as_ref().unwrap();
    assert!(dep.dependency_stale);
    assert!(dep.cycle_detected);
    assert!(
        dep.stale_or_revoked_upstream_ids
            .contains(&"K_CYC_B".to_string())
    );
    assert!(dep.missing_upstream_ids.contains(&"K_MISSING".to_string()));
}

#[test]
fn pre_ranking_auth_conflict_tiny_budget_and_reverse_order() {
    // Run twice with reversed insertion order and verify byte-identical deterministic output!
    let run_with_order = |reverse: bool| {
        let (dir, store, _mem) = init_repo();
        let mut specs = vec![
            ("K_CONF_1", "Conflict rule alpha", "mk:shared", false),
            ("K_CONF_2", "Conflict rule beta", "mk:shared", false),
            (
                "K_HIDDEN_DENIED",
                "Unauthorized conflict",
                "mk:shared",
                true,
            ),
        ];
        if reverse {
            specs.reverse();
        }
        for (id, title, mk, restricted) in specs {
            let cap = DurableLessonCapture {
                id: Some(id.into()),
                title: title.into(),
                content: "Detailed guidance body ".repeat(15),
                symptom: "conflict".into(),
                applicable_scope: "repo".into(),
                excluded_scopes: vec![],
                provenance: "file:README.md".into(),
                epistemic_class: EpistemicClass::Observation,
                author: "agent-1".into(),
                source_revision: None,
                dependency_conditions: vec![],
                depends_on_ids: vec![],
                proof_ref: None,
                event_time: None,
                decision_effective_at: None,
                expires_ts: None,
                merge_key: Some(mk.into()),
                rationale: None,
                rejected_alternatives: vec![],
                assumptions: vec![],
                reconsider_if: vec![],
                restricted,
            };
            ambient_learning::capture_durable_lesson(dir.path(), &store, &cap).unwrap();
        }

        // Tiny serialized budget (400 bytes) -> must abstain cleanly, preserve eligible conflicts,
        // and NEVER leak K_HIDDEN_DENIED in items, conflicts, or omissions!
        ambient_learning::resolve_ambient_knowledge(
            dir.path(),
            &AmbientResolveRequest {
                query: Some("conflict"),
                max_bytes: 400,
                ..Default::default()
            },
        )
        .unwrap()
    };

    let fwd = run_with_order(false);
    let rev = run_with_order(true);

    assert_eq!(fwd.status, "abstained_tiny_budget");
    assert!(fwd.abstained);
    assert!(fwd.items.is_empty());
    assert_eq!(
        fwd.conflicts,
        vec![vec!["K_CONF_1".to_string(), "K_CONF_2".to_string()]]
    );
    assert_eq!(fwd.conflicts, rev.conflicts);
    assert_eq!(fwd.omissions, rev.omissions);

    let serialized = serde_json::to_string(&fwd).unwrap();
    assert!(
        !serialized.contains("K_HIDDEN_DENIED"),
        "unauthorized ID must NEVER leak in records, conflicts, or omissions: {serialized}"
    );
}

#[test]
fn migration_rebuild_rollback_parity() {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["config", "user.name", "Decapod Test"]);
    git(dir.path(), &["config", "user.email", "test@decapod.local"]);
    fs::write(dir.path().join("README.md"), "# Parity\n").unwrap();
    git(dir.path(), &["add", "README.md"]);
    git(dir.path(), &["commit", "-q", "-m", "init"]);

    let data_root = dir.path().join(".decapod/data");
    fs::create_dir_all(&data_root).unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };

    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_PARITY_1",
            title: "Deterministic parity check",
            content: "Must match across migration, rebuild, and rollback",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "repo",
    )
    .unwrap();

    let mem = RepoMemoriaStore::open_project(dir.path()).unwrap();
    memoria_bridge::migrate_idempotent(&store, dir.path(), &mem).unwrap();
    let diff =
        memoria_bridge::shadow_read_compare(&store, dir.path(), &mem, &["parity"], None).unwrap();
    assert!(diff.equivalent);
    memoria_bridge::cutover_to_memoria(&mem, &diff).unwrap();

    let idx1 = mem.rebuild_index().unwrap();
    let pkt_mem = ambient_learning::resolve_ambient_knowledge(
        dir.path(),
        &AmbientResolveRequest {
            query: Some("parity"),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(pkt_mem.items.len(), 1);
    assert_eq!(pkt_mem.items[0].id, "K_PARITY_1");

    // Rollback preserves parity
    let rb = memoria_bridge::rollback_to_legacy_sqlite(&store, &mem).unwrap();
    assert_eq!(rb.resurrected_revoked_entries, 0);
    let idx2 = mem.rebuild_index().unwrap();
    assert_eq!(idx1.active_entry_ids, idx2.active_entry_ids);
}
