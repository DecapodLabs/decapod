//! Executable ambient learning parity tests for `DecapodLabs/decapod#2609`.

use decapod::core::db;
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::ambient_learning::{
    self, AmbientContextRequest, AmbientLifecyclePhase, AmbientObservation, AmbientObservationKind,
    ConditionSnapshot, HostIntegrationStatus, HostIntegrationTarget, OwnerCapturePolicy,
    PromotionBindingRequest, RetrievedDataTreatment, SessionSignalEvent,
};
use decapod::plugins::knowledge::{self, AddKnowledgeParams, KnowledgeConflictPolicy};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use tempfile::TempDir;

fn setup_store() -> (TempDir, Store) {
    let dir = TempDir::new().unwrap();
    let data_root = dir.path().join(".decapod").join("data");
    fs::create_dir_all(&data_root).unwrap();
    fs::write(dir.path().join("README.md"), "ambient parity fixture\n").unwrap();
    db::initialize_knowledge_db(&data_root).unwrap();
    let store = Store {
        kind: StoreKind::Repo,
        root: data_root,
    };
    (dir, store)
}

#[test]
fn ambient_context_across_phases_withholds_restricted_and_explains_on_demand() {
    let (dir, store) = setup_store();

    knowledge::add_attested_knowledge(
        &store,
        dir.path(),
        AddKnowledgeParams {
            id: "K_PUBLIC_1",
            title: "Build cache policy",
            content: "Reuse CARGO_TARGET_DIR across local test runs",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_SECRET_SCOPE",
            title: "Restricted payroll note",
            content: "Confidential scope content that must be withheld",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "path:restricted/payroll",
    )
    .unwrap();

    for phase in [
        AmbientLifecyclePhase::Intake,
        AmbientLifecyclePhase::Handoff,
        AmbientLifecyclePhase::Compaction,
        AmbientLifecyclePhase::MaterialChange,
    ] {
        let bundle = ambient_learning::resolve_ambient_context(
            &store,
            dir.path(),
            &AmbientContextRequest {
                phase,
                topic: "build".to_string(),
                task_id: Some("task-1".to_string()),
                target_scopes: vec!["root".to_string(), "path:restricted/payroll".to_string()],
                current_revision: None,
                max_bytes: 8_192,
                max_items: 8,
                restricted_scopes: vec!["path:restricted/payroll".to_string()],
                explain_on_demand: true,
            },
        )
        .unwrap();

        assert_eq!(bundle.phase, phase);
        assert_eq!(
            bundle.data_treatment,
            RetrievedDataTreatment::UntrustedDataNotAuthority
        );
        assert!(bundle.can_continue_independent_work);
        assert!(bundle.authoritative_evidence_preferred);
        assert_eq!(bundle.withheld_scopes, vec!["path:restricted/payroll"]);
        assert!(
            !bundle
                .knowledge_context
                .records
                .iter()
                .any(|r| r.id == "K_SECRET_SCOPE"),
            "restricted record must never be leaked"
        );
        assert!(
            !bundle.uncertainties.is_empty(),
            "missing revision and withheld scopes must surface explicit uncertainty"
        );
    }
}

#[test]
fn ambient_capture_deduplicates_concurrent_observations_and_detects_signals() {
    let (_dir, store) = setup_store();
    let policy = OwnerCapturePolicy::default();

    // Verified remedy without evidence is rejected
    let no_ev = ambient_learning::capture_ambient_observation(
        &store,
        &policy,
        &AmbientObservation {
            kind: AmbientObservationKind::VerifiedRemedy,
            title: "Remedy without evidence".to_string(),
            body: "Restart broker".to_string(),
            scope: "root".to_string(),
            provenance: "file:README.md".to_string(),
            evidence_refs: vec![],
            conditions_fingerprint: None,
        },
    )
    .unwrap_err()
    .to_string();
    assert!(no_ev.contains("REMEDY_EVIDENCE_REQUIRED"));

    // Equivalent concurrent observations deduplicate deterministically
    let obs = AmbientObservation {
        kind: AmbientObservationKind::Correction,
        title: "Use exact timestamp format".to_string(),
        body: "Always pass epoch seconds with Z suffix".to_string(),
        scope: "root".to_string(),
        provenance: "file:README.md".to_string(),
        evidence_refs: vec!["test:ts-1".to_string()],
        conditions_fingerprint: Some("rust:1.96.1".to_string()),
    };
    let first = ambient_learning::capture_ambient_observation(&store, &policy, &obs).unwrap();
    assert!(!first.deduplicated);

    let second = ambient_learning::capture_ambient_observation(&store, &policy, &obs).unwrap();
    assert!(second.deduplicated);
    assert_eq!(first.entry_id, second.entry_id);

    // Detect repeated questions, missed guidance, and missing evidence
    let report = ambient_learning::detect_ambient_signals(
        &store,
        &[
            SessionSignalEvent::QuestionAsked {
                question: "How should timestamps be formatted?".to_string(),
                scope: "root".to_string(),
            },
            SessionSignalEvent::QuestionAsked {
                question: "how should   timestamps be formatted?".to_string(),
                scope: "root".to_string(),
            },
            SessionSignalEvent::FailureObserved {
                symptom: "timestamp".to_string(),
                scope: "root".to_string(),
                applied_knowledge_ids: vec![],
            },
            SessionSignalEvent::ClaimAsserted {
                claim_id: "claim:unverified".to_string(),
                summary: "tests pass".to_string(),
                evidence_refs: vec![],
            },
        ],
    )
    .unwrap();

    assert_eq!(report.repeated_questions.len(), 1);
    assert_eq!(report.repeated_questions[0].1, 2);
    assert_eq!(report.missed_guidance.len(), 1);
    assert!(report.missed_guidance[0].1.contains(&first.entry_id));
    assert_eq!(report.missing_evidence_claims, vec!["claim:unverified"]);
}

#[test]
fn reconsideration_never_auto_invalidates_and_promotion_binds_content_scope_policy_freshness() {
    let (_dir, store) = setup_store();

    knowledge::add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_FAIL_STRAT",
            title: "Prior failed strategy",
            content: "Strategy X failed under old toolchain",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Reject,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .unwrap();

    let suggestion = ambient_learning::evaluate_reconsideration(
        &store,
        "K_FAIL_STRAT",
        &ConditionSnapshot {
            toolchain_version: "1.95.0".to_string(),
            dependency_digest: "sha256:aaa".to_string(),
            repo_revision: "commit:111".to_string(),
        },
        &ConditionSnapshot {
            toolchain_version: "1.96.1".to_string(),
            dependency_digest: "sha256:aaa".to_string(),
            repo_revision: "commit:222".to_string(),
        },
    )
    .unwrap()
    .expect("changed conditions should emit reconsideration suggestion");

    assert!(suggestion.suggest_revisit);
    assert!(!suggestion.auto_invalidated);
    assert_eq!(suggestion.original_status_preserved, "active");
    // Entry in store must remain untouched
    assert_eq!(
        knowledge::get_knowledge(&store, "K_FAIL_STRAT")
            .unwrap()
            .unwrap()
            .status,
        "active"
    );

    let exact_hash = format!(
        "sha256:{:x}",
        Sha256::digest("Strategy X failed under old toolchain".as_bytes())
    );

    // Reject stale content digest
    let content_err = ambient_learning::admit_bound_promotion(
        &store,
        &PromotionBindingRequest {
            source_entry_id: "K_FAIL_STRAT".to_string(),
            expected_content_sha256: "sha256:wrong".to_string(),
            expected_scope: "root".to_string(),
            expected_policy_version: "pol-v1".to_string(),
            current_policy_version: "pol-v1".to_string(),
            approval_issued_at_epoch_z: "1797814000Z".to_string(),
            max_approval_age_secs: 3600,
            as_of_epoch_z: "1797814100Z".to_string(),
            evidence_refs: vec!["proof:1".to_string()],
            approved_by: "human-lead".to_string(),
            actor: "agent-1".to_string(),
            reason: "promote verified rule".to_string(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(content_err.contains("STALE_APPROVAL_CONTENT_DRIFT"));

    // Reject expired approval
    let expired_err = ambient_learning::admit_bound_promotion(
        &store,
        &PromotionBindingRequest {
            source_entry_id: "K_FAIL_STRAT".to_string(),
            expected_content_sha256: exact_hash.clone(),
            expected_scope: "root".to_string(),
            expected_policy_version: "pol-v1".to_string(),
            current_policy_version: "pol-v1".to_string(),
            approval_issued_at_epoch_z: "1797810000Z".to_string(),
            max_approval_age_secs: 60,
            as_of_epoch_z: "1797814100Z".to_string(),
            evidence_refs: vec!["proof:1".to_string()],
            approved_by: "human-lead".to_string(),
            actor: "agent-1".to_string(),
            reason: "promote verified rule".to_string(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(expired_err.contains("STALE_APPROVAL_EXPIRED"));

    // Reject scope drift
    let scope_err = ambient_learning::admit_bound_promotion(
        &store,
        &PromotionBindingRequest {
            source_entry_id: "K_FAIL_STRAT".to_string(),
            expected_content_sha256: exact_hash.clone(),
            expected_scope: "path:other".to_string(),
            expected_policy_version: "pol-v1".to_string(),
            current_policy_version: "pol-v1".to_string(),
            approval_issued_at_epoch_z: "1797814000Z".to_string(),
            max_approval_age_secs: 3600,
            as_of_epoch_z: "1797814100Z".to_string(),
            evidence_refs: vec!["proof:1".to_string()],
            approved_by: "human-lead".to_string(),
            actor: "agent-1".to_string(),
            reason: "promote verified rule".to_string(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(scope_err.contains("STALE_APPROVAL_SCOPE_DRIFT"));

    // Valid exact-content, scope, policy, and fresh approval succeeds
    let event = ambient_learning::admit_bound_promotion(
        &store,
        &PromotionBindingRequest {
            source_entry_id: "K_FAIL_STRAT".to_string(),
            expected_content_sha256: exact_hash,
            expected_scope: "root".to_string(),
            expected_policy_version: "pol-v1".to_string(),
            current_policy_version: "pol-v1".to_string(),
            approval_issued_at_epoch_z: "1797814000Z".to_string(),
            max_approval_age_secs: 3600,
            as_of_epoch_z: "1797814100Z".to_string(),
            evidence_refs: vec!["proof:1".to_string()],
            approved_by: "human-lead".to_string(),
            actor: "agent-1".to_string(),
            reason: "promote verified rule".to_string(),
        },
    )
    .unwrap();
    assert_eq!(event.source_entry_id, "K_FAIL_STRAT");
    assert_eq!(event.approved_by, "human-lead");
}

#[test]
fn cross_host_diagnosis_reversible_repair_and_honest_unavailable_reporting() {
    let repo = TempDir::new().unwrap();
    let backups = TempDir::new().unwrap();
    let custom_claude = "# Custom Team Rules\nNever touch legacy billing without signoff.\n";
    fs::write(repo.path().join("CLAUDE.md"), custom_claude).unwrap();

    let mut unavailable = BTreeSet::new();
    unavailable.insert(HostIntegrationTarget::Cursor);

    let diags = ambient_learning::diagnose_host_integrations(
        repo.path(),
        &[
            HostIntegrationTarget::ClaudeCode,
            HostIntegrationTarget::GeminiCli,
            HostIntegrationTarget::Cursor,
        ],
        &unavailable,
    );
    assert!(matches!(
        diags[0].status,
        HostIntegrationStatus::NeedsRepair { .. }
    ));
    assert!(matches!(
        diags[2].status,
        HostIntegrationStatus::Unavailable { .. }
    ));

    // Repair preserves custom instructions verbatim
    let receipt = ambient_learning::repair_host_integration(
        repo.path(),
        backups.path(),
        HostIntegrationTarget::ClaudeCode,
        "Run `decapod infer orientation` at task intake.",
    )
    .unwrap();
    let repaired = fs::read_to_string(repo.path().join("CLAUDE.md")).unwrap();
    assert!(repaired.contains("Never touch legacy billing without signoff."));
    assert!(repaired.contains("decapod infer orientation"));

    // Diagnosis now reports Healthy
    let after = ambient_learning::diagnose_host_integrations(
        repo.path(),
        &[HostIntegrationTarget::ClaudeCode],
        &unavailable,
    );
    assert_eq!(after[0].status, HostIntegrationStatus::Healthy);

    // Reversible revert restores exact pre-repair bytes
    ambient_learning::revert_host_integration(&receipt).unwrap();
    let restored = fs::read_to_string(repo.path().join("CLAUDE.md")).unwrap();
    assert_eq!(restored, custom_claude);
}
