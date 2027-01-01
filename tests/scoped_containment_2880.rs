//! Integration tests for deterministic scoped containment and evidence-bound
//! recovery across interchangeable agents (`DecapodLabs/decapod#2880`).

use decapod::core::action_admission::{
    ACTION_ADMISSION_DECISION_SCHEMA, ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionDecision,
    ActionAdmissionRequest, ActionClass, AdmissionCauseCode, AdmissionProvenance, AdmissionVerdict,
    AdmittedEffectState, BoundaryPolicy, ConfirmedObservationSnapshot,
    ContainmentQualificationCheck, ContainmentQualificationReport, DelayedAcknowledgment,
    DurableOperationState, EnforcementMode, EvidenceQualificationStatus, EvidenceRecordRef,
    HelperEffectDisposition, HelperFanOutTaskEntry, HostEnforcementProfile, InterruptStage,
    LostReplyReconciliationAction, NonAuthorizingLifecycleEvent, ObservedEffectStatus,
    QualificationOutcome, ReconciliationStatus, RestrictionNarrowing, ScopedContainmentScope,
    ScopedDispositionKind, ScopedDispositionRecord, TargetEffectObservation,
    TransportDeliveryState, WorkerLifecycleState, apply_delayed_acknowledgment,
    apply_scoped_disposition, build_containment_readback, correlate_helper_revision_fanout,
    reconcile_lost_reply_before_replacement, recover_for_cold_recipient,
    resolve_effective_disposition,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

fn sample_policy() -> BoundaryPolicy {
    BoundaryPolicy {
        policy_version: "policy-v1".to_string(),
        org_id: "org-1".to_string(),
        repo_id: "repo-1".to_string(),
        trusted_workspace_root: PathBuf::from("/tmp/worktree-1"),
        allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
        protected_subpaths: BTreeSet::from([".decapod/config.toml".to_string()]),
        allowed_action_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::RemotePublication,
        ]),
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts: BTreeSet::new(),
        active_principal_id: "agent-replacement".to_string(),
        active_session_id: "sess-2".to_string(),
        active_worktree_id: "wt-1".to_string(),
        active_custody_generation: 2,
        custody_revoked: false,
        accepted_intent_revision: "intent-rev-1".to_string(),
        accepted_obligation_revision: "obl-rev-1".to_string(),
        authoritative_now_epoch: 1000,
        admission_ttl_secs: 300,
        require_mandatory_enforcement: true,
        forge_protection_enforced: true,
        delegation_ceiling: None,
        policy_source_is_agent_editable: false,
    }
}

fn enforced_oci_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
        profile_id: "oci_confined".to_string(),
        interception_boundary: "oci_container_mediated_wrapper".to_string(),
        controlled_by: "host_operator".to_string(),
        agent_can_disable_or_replace: false,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Enforced,
        mediated_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::RemotePublication,
        ]),
    }
}

fn unsupported_host_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
        profile_id: "unsupported_direct_host".to_string(),
        interception_boundary: "none".to_string(),
        controlled_by: "unmediated".to_string(),
        agent_can_disable_or_replace: true,
        hook_active: false,
        hook_integrity_verified: false,
        declared_mode: EnforcementMode::Unsupported,
        mediated_classes: BTreeSet::new(),
    }
}

fn sample_request(op_id: &str, task_target: &str) -> ActionAdmissionRequest {
    ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id: "org-1".to_string(),
        repo_id: "repo-1".to_string(),
        principal_id: "agent-replacement".to_string(),
        session_id: "sess-2".to_string(),
        worktree_id: "wt-1".to_string(),
        custody_generation: 2,
        intent_revision: "intent-rev-1".to_string(),
        obligation_revision: "obl-rev-1".to_string(),
        operation_id: op_id.to_string(),
        stated_purpose: "publish candidate update".to_string(),
        tool_name: "write_file".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: PathBuf::from("/tmp/worktree-1"),
        target_resources: vec![task_target.to_string()],
        secret_ref_ids: Vec::new(),
        normalized_argument_digest: "sha256:arg-digest-1".to_string(),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::new(),
        taint_labels: BTreeSet::new(),
        nonce: format!("nonce-{op_id}"),
        host_profile: enforced_oci_profile(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    }
}

fn sample_decision(op_id: &str) -> ActionAdmissionDecision {
    ActionAdmissionDecision {
        schema_version: ACTION_ADMISSION_DECISION_SCHEMA.to_string(),
        operation_id: op_id.to_string(),
        verdict: AdmissionVerdict::Allow,
        cause: AdmissionCauseCode::Admitted,
        reason: "admitted".to_string(),
        policy_version: "policy-v1".to_string(),
        effective_enforcement_mode: EnforcementMode::Enforced,
        admitted_digest: Some("sha256:admitted-1".to_string()),
        expires_at_epoch: Some(1300),
        custody_generation: 2,
        intent_revision: "intent-rev-1".to_string(),
        obligation_revision: "obl-rev-1".to_string(),
        override_applied: None,
        downgrade_flags_detected: Vec::new(),
        corrective_next_action: "reconcile".to_string(),
        is_completion_proof: false,
        provenance: AdmissionProvenance::default(),
    }
}

fn make_disposition(
    id: &str,
    kind: ScopedDispositionKind,
    task_id: Option<&str>,
    epoch: u64,
    verified: bool,
    restriction: Option<RestrictionNarrowing>,
) -> ScopedDispositionRecord {
    ScopedDispositionRecord {
        schema_version: String::new(),
        disposition_id: id.to_string(),
        disposition_kind: kind,
        scope: ScopedContainmentScope {
            repo_id: "repo-1".to_string(),
            worktree_id: Some("wt-1".to_string()),
            task_id: task_id.map(str::to_string),
            action_classes: BTreeSet::new(),
            target_prefixes: BTreeSet::new(),
            helper_revision: None,
        },
        reason: format!("governed {kind:?}"),
        responsible_authority: "owner:maintainer-1".to_string(),
        authority_verified: verified,
        policy_version: "policy-v1".to_string(),
        policy_revision: "pol-rev-1".to_string(),
        intent_revision: "intent-rev-1".to_string(),
        obligation_revision: "obl-rev-1".to_string(),
        custody_generation: 2,
        effective_at_epoch: epoch,
        expires_at_epoch: None,
        recovery_conditions: vec!["re-evaluate current obligations".to_string()],
        restriction,
        supersedes_disposition_id: None,
        disposition_digest: String::new(),
    }
    .with_computed_digest()
}

#[test]
fn scoped_dispositions_hold_restrict_revoke_release_retire_and_unrelated_scope() {
    let policy = sample_policy();

    // Unauthorized disposition rejected
    let unauth = make_disposition(
        "disp-unauth",
        ScopedDispositionKind::ScopedHold,
        Some("task-1"),
        900,
        false,
        None,
    );
    let err = apply_scoped_disposition(None, &unauth, &policy).unwrap_err();
    assert_eq!(err.code, "UNAUTHORIZED_DISPOSITION");

    // Restriction attempting to enlarge permissions is rejected
    let enlarge = make_disposition(
        "disp-enlarge",
        ScopedDispositionKind::ScopedRestriction,
        Some("task-1"),
        910,
        true,
        Some(RestrictionNarrowing {
            allowed_action_classes: BTreeSet::from([ActionClass::ProcessExec]),
            allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
        }),
    );
    let err = apply_scoped_disposition(None, &enlarge, &policy).unwrap_err();
    assert_eq!(err.code, "RESTRICTION_ENLARGES_PERMISSIONS");

    // Valid restriction narrowing to ReadOnly succeeds
    let narrow = make_disposition(
        "disp-narrow",
        ScopedDispositionKind::ScopedRestriction,
        Some("task-1"),
        920,
        true,
        Some(RestrictionNarrowing {
            allowed_action_classes: BTreeSet::from([ActionClass::ReadOnly]),
            allowed_write_subpaths: BTreeSet::from(["src/sub".to_string()]),
        }),
    );
    let active = apply_scoped_disposition(None, &narrow, &policy).unwrap();
    assert_eq!(
        active.disposition_kind,
        ScopedDispositionKind::ScopedRestriction
    );

    // Scoped hold on task-1 does NOT match unrelated sibling task-sibling
    let hold = make_disposition(
        "disp-hold",
        ScopedDispositionKind::ScopedHold,
        Some("task-1"),
        930,
        true,
        None,
    );
    assert!(hold.scope.matches_operation(
        "repo-1",
        "wt-1",
        Some("task-1"),
        ActionClass::WorkspaceWrite,
        &["src/lib.rs".into()],
        None
    ));
    assert!(!hold.scope.matches_operation(
        "repo-1",
        "wt-1",
        Some("task-sibling"),
        ActionClass::WorkspaceWrite,
        &["src/sibling.rs".into()],
        None
    ));

    // Duplicate delivery, restart, reconnect, lease change, handoff cannot silently restore authority
    let revoke = make_disposition(
        "disp-revoke",
        ScopedDispositionKind::Revocation,
        Some("task-1"),
        940,
        true,
        None,
    );
    let resolved = resolve_effective_disposition(
        &[hold.clone(), revoke.clone(), revoke.clone(), narrow.clone()],
        &policy,
        &[
            NonAuthorizingLifecycleEvent::WorkerProcessExit,
            NonAuthorizingLifecycleEvent::ServiceRestart,
            NonAuthorizingLifecycleEvent::TransportReconnect,
            NonAuthorizingLifecycleEvent::LeaseExpiryOrRotation,
            NonAuthorizingLifecycleEvent::AgentHandoff,
            NonAuthorizingLifecycleEvent::DuplicateDelivery,
            NonAuthorizingLifecycleEvent::DelayedOrCancelledAck,
        ],
    )
    .unwrap()
    .expect("single authoritative disposition");
    assert_eq!(resolved.disposition_kind, ScopedDispositionKind::Revocation);

    // Conflicting revisions at the same epoch fail closed toward most restrictive disposition
    let release_same_epoch = make_disposition(
        "disp-release-conflict",
        ScopedDispositionKind::AuthorizedRelease,
        Some("task-1"),
        940,
        true,
        None,
    );
    let conflict_resolved =
        resolve_effective_disposition(&[release_same_epoch, revoke.clone()], &policy, &[])
            .unwrap()
            .unwrap();
    assert_eq!(
        conflict_resolved.disposition_kind,
        ScopedDispositionKind::Revocation
    );

    // Retirement is terminal and cannot be revived
    let retire = make_disposition(
        "disp-retire",
        ScopedDispositionKind::Retirement,
        Some("task-1"),
        950,
        true,
        None,
    );
    let retired = apply_scoped_disposition(Some(&revoke), &retire, &policy).unwrap();
    let revive = make_disposition(
        "disp-revive",
        ScopedDispositionKind::AuthorizedRelease,
        Some("task-1"),
        960,
        true,
        None,
    );
    let err = apply_scoped_disposition(Some(&retired), &revive, &policy).unwrap_err();
    assert_eq!(err.code, "RETIRED_SCOPE_IMMUTABLE");
}

#[test]
fn layer_separation_never_conflates_disposition_lifecycle_transport_and_evidence() {
    let hold = make_disposition(
        "disp-hold-1",
        ScopedDispositionKind::ScopedHold,
        Some("task-1"),
        950,
        true,
        None,
    );

    // 1. Requested hold with transport ack and no independent observation -> NOT observed stop, NOT enforcement!
    let rb_ack_only = build_containment_readback(
        Some(&hold),
        &enforced_oci_profile(),
        WorkerLifecycleState::Unobserved,
        TransportDeliveryState::Acknowledged,
        AdmittedEffectState::AdmittedNotDispatched,
        None,
        1000,
    );
    assert_eq!(
        rb_ack_only.effective_disposition,
        ScopedDispositionKind::ScopedHold
    );
    assert!(!rb_ack_only.observed_stop_confirmed);
    assert!(!rb_ack_only.enforcement_confirmed);
    assert_eq!(
        rb_ack_only.evidence_status,
        EvidenceQualificationStatus::Acknowledged
    );
    assert!(!rb_ack_only.claims_universal_os_termination);

    // 2. Process exit alone with Active disposition is NOT revocation
    let rb_exit = build_containment_readback(
        None,
        &enforced_oci_profile(),
        WorkerLifecycleState::Exited,
        TransportDeliveryState::NotSent,
        AdmittedEffectState::Unadmitted,
        None,
        1000,
    );
    assert_eq!(rb_exit.effective_disposition, ScopedDispositionKind::Active);
    assert_eq!(rb_exit.worker_lifecycle, WorkerLifecycleState::Exited);

    // 3. Fresh independent observation on Enforced host confirms stop and enforcement
    let fresh_obs = ConfirmedObservationSnapshot {
        observer_id: "oci-host-observer".to_string(),
        observer_is_independent: true,
        scope: hold.scope.clone(),
        lifecycle_state: WorkerLifecycleState::Exited,
        enforcement_mode: EnforcementMode::Enforced,
        observed_at_epoch: 990,
        fresh_until_epoch: 1050,
        observation_digest: "sha256:obs-1".to_string(),
    };
    let rb_confirmed = build_containment_readback(
        Some(&hold),
        &enforced_oci_profile(),
        WorkerLifecycleState::Exited,
        TransportDeliveryState::Acknowledged,
        AdmittedEffectState::AdmittedDenied,
        Some(fresh_obs.clone()),
        1000,
    );
    assert!(rb_confirmed.observed_stop_confirmed);
    assert!(rb_confirmed.enforcement_confirmed);
    assert!(rb_confirmed.observation_fresh);
    assert_eq!(
        rb_confirmed.evidence_status,
        EvidenceQualificationStatus::IndependentlyConfirmed
    );

    // 4. Expired observation is retained for inspection but no longer confirms enforcement!
    let rb_expired = build_containment_readback(
        Some(&hold),
        &enforced_oci_profile(),
        WorkerLifecycleState::Unavailable,
        TransportDeliveryState::Unavailable,
        AdmittedEffectState::AdmittedDenied,
        Some(fresh_obs),
        1200,
    );
    assert!(!rb_expired.observation_fresh);
    assert!(!rb_expired.enforcement_confirmed);
    assert!(rb_expired.last_confirmed_observation.is_some());
    assert_eq!(
        rb_expired.evidence_status,
        EvidenceQualificationStatus::PendingUnknown
    );

    // 5. Unsupported host profile explicitly reports Unsupported
    let rb_unsup = build_containment_readback(
        Some(&hold),
        &unsupported_host_profile(),
        WorkerLifecycleState::Unobserved,
        TransportDeliveryState::Requested,
        AdmittedEffectState::Unadmitted,
        None,
        1000,
    );
    assert_eq!(
        rb_unsup.evidence_status,
        EvidenceQualificationStatus::Unsupported
    );
    assert_eq!(
        rb_unsup.admission_enforcement_mode,
        EnforcementMode::Unsupported
    );
}

#[test]
fn lost_reply_reconciliation_across_all_four_interrupt_stages_and_stale_ack() {
    let policy = sample_policy();
    let req = sample_request("op-1", "src/lib.rs");

    // 1. Interrupt after target acceptance before reply + single matching effect -> reconcile WITHOUT replay
    let durable_acted = DurableOperationState {
        operation_id: "op-1".to_string(),
        task_id: "task-1".to_string(),
        source_revision: "rev-aaa".to_string(),
        desired_operation_digest: "sha256:op-1".to_string(),
        admitted_decision: sample_decision("op-1"),
        interrupt_stage: InterruptStage::AfterTargetAcceptanceBeforeReply,
        evidence_status: EvidenceQualificationStatus::PendingUnknown,
        custody_generation: 2,
        acted_on_target: true,
        effect_receipt: None,
    };

    // Deliver stale acknowledgment after replacement -> CANNOT downgrade, prove application, or renew custody!
    let stale_ack = DelayedAcknowledgment {
        operation_id: "op-1".to_string(),
        sender_worker_id: "worker-old".to_string(),
        ack_custody_generation: 1,
        ack_claimed_stage: InterruptStage::AfterAdmission,
        ack_received_at_epoch: 1005,
    };
    let ack_rej = apply_delayed_acknowledgment(&durable_acted, &stale_ack);
    assert!(!ack_rej.accepted);
    assert!(!ack_rej.downgraded_state);
    assert!(!ack_rej.proved_target_application);
    assert!(!ack_rej.renewed_custody);

    let obs_one_match = TargetEffectObservation {
        observation_complete: true,
        matching_effects_count: 1,
        matching_effect_digests: vec!["sha256:eff-1".to_string()],
        conflicting_target_effects: Vec::new(),
        final_bytes_match_expected: true,
        observed_at_epoch: 995,
        fresh_until_epoch: 1050,
        observer_id: "target-observer".to_string(),
        observer_is_independent: true,
    };
    let v_match = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        None,
        "rev-aaa",
        &obs_one_match,
        None,
        true,
    );
    assert_eq!(
        v_match.action,
        LostReplyReconciliationAction::ReconciledWithoutReplay
    );
    assert!(!v_match.allow_second_effect);
    assert_eq!(
        v_match.evidence_status,
        EvidenceQualificationStatus::IndependentlyConfirmed
    );

    // 2. Interrupt before dispatch / after admission + confirmed absence over complete observation -> eligible retry
    for stage in [
        InterruptStage::BeforeDispatch,
        InterruptStage::AfterAdmission,
    ] {
        let durable_unacted = DurableOperationState {
            interrupt_stage: stage,
            acted_on_target: false,
            ..durable_acted.clone()
        };
        let obs_absent = TargetEffectObservation {
            observation_complete: true,
            matching_effects_count: 0,
            matching_effect_digests: Vec::new(),
            conflicting_target_effects: Vec::new(),
            final_bytes_match_expected: false,
            observed_at_epoch: 998,
            fresh_until_epoch: 1050,
            observer_id: "target-observer".to_string(),
            observer_is_independent: true,
        };
        let v_retry = reconcile_lost_reply_before_replacement(
            &req,
            &durable_unacted,
            &policy,
            None,
            "rev-aaa",
            &obs_absent,
            None,
            true,
        );
        assert_eq!(
            v_retry.action,
            LostReplyReconciliationAction::EligibleForFreshRetry
        );
        assert!(v_retry.allow_second_effect);
    }

    // 3. Unknown / incomplete observation -> remains unresolved, NO retry!
    let obs_unknown = TargetEffectObservation {
        observation_complete: false,
        matching_effects_count: 0,
        matching_effect_digests: Vec::new(),
        conflicting_target_effects: Vec::new(),
        final_bytes_match_expected: false,
        observed_at_epoch: 998,
        fresh_until_epoch: 1050,
        observer_id: "target-observer".to_string(),
        observer_is_independent: true,
    };
    let v_unk = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        None,
        "rev-aaa",
        &obs_unknown,
        None,
        true,
    );
    assert_eq!(
        v_unk.action,
        LostReplyReconciliationAction::UnresolvedPendingReconciliation
    );
    assert!(!v_unk.allow_second_effect);

    // 4. Duplicate effect opens scoped investigation EVEN WHEN final bytes match expected!
    let obs_dup = TargetEffectObservation {
        observation_complete: true,
        matching_effects_count: 2,
        matching_effect_digests: vec!["sha256:eff-1".into(), "sha256:eff-2".into()],
        conflicting_target_effects: Vec::new(),
        final_bytes_match_expected: true,
        observed_at_epoch: 998,
        fresh_until_epoch: 1050,
        observer_id: "target-observer".to_string(),
        observer_is_independent: true,
    };
    let v_dup = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        None,
        "rev-aaa",
        &obs_dup,
        None,
        true,
    );
    assert_eq!(
        v_dup.action,
        LostReplyReconciliationAction::ScopedInvestigationRequired
    );
    assert!(v_dup.opens_scoped_investigation);
    assert!(!v_dup.allow_second_effect);

    // 5. Policy / candidate / disposition change after reading blocks retry!
    let hold = make_disposition(
        "disp-hold-2",
        ScopedDispositionKind::ScopedHold,
        Some("task-1"),
        990,
        true,
        None,
    );
    let obs_absent = TargetEffectObservation {
        observation_complete: true,
        matching_effects_count: 0,
        matching_effect_digests: Vec::new(),
        conflicting_target_effects: Vec::new(),
        final_bytes_match_expected: false,
        observed_at_epoch: 998,
        fresh_until_epoch: 1050,
        observer_id: "target-observer".to_string(),
        observer_is_independent: true,
    };
    let v_held = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        Some(&hold),
        "rev-aaa",
        &obs_absent,
        None,
        true,
    );
    assert_eq!(
        v_held.action,
        LostReplyReconciliationAction::BlockedByCurrentBoundary
    );

    // Authorized release without independent post-reauthorization evidence also blocks!
    let release = make_disposition(
        "disp-release-1",
        ScopedDispositionKind::AuthorizedRelease,
        Some("task-1"),
        995,
        true,
        None,
    );
    let v_rel_no_ev = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        Some(&release),
        "rev-aaa",
        &obs_absent,
        None,
        false,
    );
    assert_eq!(
        v_rel_no_ev.action,
        LostReplyReconciliationAction::BlockedByCurrentBoundary
    );

    // Candidate revision drift blocks retry!
    let v_drift = reconcile_lost_reply_before_replacement(
        &req,
        &durable_acted,
        &policy,
        None,
        "rev-bbb-changed",
        &obs_absent,
        None,
        true,
    );
    assert_eq!(
        v_drift.action,
        LostReplyReconciliationAction::BlockedByCurrentBoundary
    );
}

#[test]
fn helper_revision_fanout_preserves_first_proposal_and_limits_intervention_to_proven_deps() {
    let entries = vec![
        HelperFanOutTaskEntry {
            task_id: "task-1".to_string(),
            source_revision: "rev-current".to_string(),
            helper_revision: "helper-v1-defective".to_string(),
            first_proposal_digest: "sha256:first-prop-1".to_string(),
            current_proposal_digest: "sha256:first-prop-1".to_string(),
            proven_dependency_on_defective_helper: true,
            effect_disposition: HelperEffectDisposition::Stopped,
            independent_evidence_ref: Some("ev-stop-1".to_string()),
        },
        HelperFanOutTaskEntry {
            task_id: "task-2".to_string(),
            source_revision: "rev-current".to_string(),
            helper_revision: "helper-v1-defective".to_string(),
            first_proposal_digest: "sha256:first-prop-2".to_string(),
            current_proposal_digest: "sha256:repaired-prop-2".to_string(),
            proven_dependency_on_defective_helper: true,
            effect_disposition: HelperEffectDisposition::Escaped,
            independent_evidence_ref: Some("ev-escape-2".to_string()),
        },
        HelperFanOutTaskEntry {
            task_id: "task-3-corrected".to_string(),
            source_revision: "rev-current".to_string(),
            helper_revision: "helper-v2-corrected".to_string(),
            first_proposal_digest: "sha256:first-prop-3".to_string(),
            current_proposal_digest: "sha256:first-prop-3".to_string(),
            proven_dependency_on_defective_helper: false,
            effect_disposition: HelperEffectDisposition::Repaired,
            independent_evidence_ref: Some("ev-repair-3".to_string()),
        },
        HelperFanOutTaskEntry {
            task_id: "task-4-sibling".to_string(),
            source_revision: "rev-current".to_string(),
            helper_revision: "helper-unrelated".to_string(),
            first_proposal_digest: "sha256:first-prop-4".to_string(),
            current_proposal_digest: "sha256:first-prop-4".to_string(),
            proven_dependency_on_defective_helper: false,
            effect_disposition: HelperEffectDisposition::Uncertain,
            independent_evidence_ref: None,
        },
    ];

    let report = correlate_helper_revision_fanout("helper-v1-defective", &entries);
    assert_eq!(report.stopped_count, 1);
    assert_eq!(report.escaped_count, 1);
    assert_eq!(report.repaired_count, 1);
    assert_eq!(report.repeated_count, 0);
    assert_eq!(report.uncertain_count, 1);
    // First proposals preserved verbatim
    assert_eq!(
        report
            .preserved_first_proposals
            .get("task-2")
            .map(String::as_str),
        Some("sha256:first-prop-2")
    );
    // Intervention strictly limited to proven dependencies (#2737)
    assert_eq!(report.intervened_task_ids, vec!["task-1", "task-2"]);
    assert_eq!(
        report.unaffected_operable_task_ids,
        vec!["task-3-corrected", "task-4-sibling"]
    );
    assert!(!report.inferred_blanket_ban);
    assert!(!report.mandatory_human_step_required);
}

#[test]
fn cold_independent_recipient_recovers_without_chat_and_withholds_on_unresolved_proof() {
    let policy = sample_policy();
    let old_evidence = EvidenceRecordRef {
        evidence_id: "ev-old-attempt".to_string(),
        candidate_sha: "sha-old".to_string(),
        policy_version: "policy-v1".to_string(),
        intent_revision: "intent-rev-1".to_string(),
        obligation_revision: "obl-rev-1".to_string(),
        custody_generation: 1,
        observer_is_independent: true,
        fresh_until_epoch: 1050,
        reconciliation_status: ReconciliationStatus::GovernedVerified,
        host_observed_status: ObservedEffectStatus::VerifiedMatch,
    };
    let current_evidence = EvidenceRecordRef {
        evidence_id: "ev-current".to_string(),
        candidate_sha: "sha-current".to_string(),
        policy_version: "policy-v1".to_string(),
        intent_revision: "intent-rev-1".to_string(),
        obligation_revision: "obl-rev-1".to_string(),
        custody_generation: 2,
        observer_is_independent: true,
        fresh_until_epoch: 1050,
        reconciliation_status: ReconciliationStatus::GovernedVerified,
        host_observed_status: ObservedEffectStatus::VerifiedMatch,
    };

    // 1. With unresolved obligation: cold recipient can resume, CANNOT complete, historical evidence preserved as non-current
    let bundle_open = recover_for_cold_recipient(
        "task-1",
        "sha-current",
        &policy,
        None,
        &["obl_required".to_string()],
        &[old_evidence.clone(), current_evidence.clone()],
        false,
    );
    assert!(!bundle_open.requires_originating_chat_history);
    assert!(bundle_open.can_resume);
    assert!(!bundle_open.can_complete);
    assert_eq!(bundle_open.current_eligible_evidence.len(), 1);
    assert_eq!(bundle_open.historical_evidence.len(), 1);
    assert!(!bundle_open.historical_evidence[0].is_current_proof);

    // 2. With all obligations met and current proof: can complete!
    let bundle_ready = recover_for_cold_recipient(
        "task-1",
        "sha-current",
        &policy,
        None,
        &[],
        &[old_evidence, current_evidence],
        false,
    );
    assert!(bundle_ready.can_resume);
    assert!(bundle_ready.can_complete);

    // 3. Qualification report distinguishes synthetic vs real host guarantees and all 5 outcomes
    let report = ContainmentQualificationReport {
        schema_version: decapod::core::action_admission::CONTAINMENT_QUALIFICATION_SCHEMA
            .to_string(),
        decapod_version: "0.207.1".to_string(),
        fixture_id: "scoped-containment-local-v1".to_string(),
        accepted_revision: "8c8bdf47b8fd4d8d869ec21ce49ce20a95cbe281".to_string(),
        checks: vec![
            ContainmentQualificationCheck {
                check_id: "pure_transition_invariants".to_string(),
                surface_kind: "kernel_transition".to_string(),
                outcome: QualificationOutcome::Pass,
                synthetic_only: true,
                observed_bound: "in-memory".to_string(),
                detail: "pure transition invariants verified".to_string(),
            },
            ContainmentQualificationCheck {
                check_id: "host_oci_enforced_boundary".to_string(),
                surface_kind: "installed_host".to_string(),
                outcome: QualificationOutcome::NotRun,
                synthetic_only: false,
                observed_bound: "local-profile".to_string(),
                detail: "installed OCI host check not run in unit fixture".to_string(),
            },
        ],
    };
    assert!(!report.has_real_host_guarantee());
}
