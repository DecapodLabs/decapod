use decapod::core::branch_readiness_proof::{
    BRANCH_READINESS_PROOF_SCHEMA_VERSION, BranchReadinessDisposition, BranchReadinessReason,
    BranchReadinessSubject, EnforcementScope, ModelAssessmentPolicy, ModelAssessmentRecord,
    ModelAssessmentStatus, RequiredCheckRecord, evaluate_branch_readiness_proof,
};

fn valid_local_subject() -> BranchReadinessSubject {
    BranchReadinessSubject {
        task_id: "bugs_01ma3epxxy8g8vck".to_string(),
        intent_digest: "sha256:intent-1052-v1".to_string(),
        actor_id: "antigravity-train21".to_string(),
        tenant_id: "decapodlabs".to_string(),
        custody_generation: 3,
        current_head_sha: "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111".to_string(),
        current_accepted_base_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
        current_policy_epoch: "epoch-v0.194.1".to_string(),
        out_of_scope_mutation_detected: false,
        pending_plan_contradictions: vec![],
        pending_spec_review_decisions: vec![],
        required_check_names: vec![
            "pre-build-validate".to_string(),
            "cargo-test-core".to_string(),
        ],
        observed_checks: vec![
            RequiredCheckRecord {
                name: "pre-build-validate".to_string(),
                provider: "native".to_string(),
                executed: true,
                passed: true,
                candidate_head_sha: "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111".to_string(),
                accepted_base_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
                policy_epoch: "epoch-v0.194.1".to_string(),
                evidence_id: "ev-prebuild-01".to_string(),
                agent_controlled_name: false,
                modified_workflow_bypass: false,
            },
            RequiredCheckRecord {
                name: "cargo-test-core".to_string(),
                provider: "native".to_string(),
                executed: true,
                passed: true,
                candidate_head_sha: "aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111".to_string(),
                accepted_base_sha: "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261".to_string(),
                policy_epoch: "epoch-v0.194.1".to_string(),
                evidence_id: "ev-core-02".to_string(),
                agent_controlled_name: false,
                modified_workflow_bypass: false,
            },
        ],
        evidence_actor_id: "antigravity-train21".to_string(),
        evidence_tenant_id: "decapodlabs".to_string(),
        evidence_custody_generation: 3,
        forged_completion_claimed: false,
        assessment_policy: ModelAssessmentPolicy::Disabled,
        model_assessment: None,
        required_enforcement_scope: EnforcementScope::LocalMediatedOnly,
        remote_forge_certificate_verified: false,
    }
}

#[test]
fn valid_local_work_admits_with_explicit_local_mediated_scope_and_four_question_export() {
    let subject = valid_local_subject();
    let verdict = evaluate_branch_readiness_proof(&subject);
    assert_eq!(
        verdict.schema_version,
        BRANCH_READINESS_PROOF_SCHEMA_VERSION
    );
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Ready);
    assert!(verdict.admitted);
    assert!(verdict.local_mediated_only);
    assert!(verdict.reasons.is_empty());
    assert_eq!(
        verdict.four_question_summary.verified_evidence_ids,
        vec!["ev-prebuild-01", "ev-core-02"]
    );
    assert!(
        verdict
            .four_question_summary
            .historical_observations
            .is_empty()
    );
    assert!(verdict.public_status_export.admitted_for_forge_gate);
    assert_eq!(
        verdict.public_status_export.enforcement_scope,
        EnforcementScope::LocalMediatedOnly
    );
}

#[test]
fn controls_b_c_d_e_f_h_reject_plan_contradictions_stale_history_forged_claims_and_unmet_forge() {
    // Control B: Checks pass, but pending plan contradiction & spec-review block admission.
    let mut plan_blocked = valid_local_subject();
    plan_blocked
        .pending_plan_contradictions
        .push("contradiction:scope-overlap".to_string());
    plan_blocked
        .pending_spec_review_decisions
        .push("SECURITY.md".to_string());
    let verdict = evaluate_branch_readiness_proof(&plan_blocked);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Blocked);
    assert!(!verdict.admitted);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::PlanContradictionPending)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::SpecReviewPending)
    );

    // Controls C & D & F: Obsolete candidate head, moved base, and superseded custody generation
    // yield Stale while preserving the historical observations without discarding them.
    let mut stale = valid_local_subject();
    stale.current_head_sha = "bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222".to_string();
    stale.current_accepted_base_sha = "cccc3333cccc3333cccc3333cccc3333cccc3333".to_string();
    stale.custody_generation = 4;
    let verdict = evaluate_branch_readiness_proof(&stale);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Stale);
    assert!(!verdict.admitted);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::StaleCandidateHead)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::AcceptedBaseMoved)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::CustodyGenerationMismatch)
    );
    assert_eq!(
        verdict.four_question_summary.historical_observations.len(),
        2
    );
    assert!(
        verdict
            .four_question_summary
            .verified_evidence_ids
            .is_empty()
    );

    // Control E: Agent-controlled check name / modified workflow bypass / forged completion.
    let mut forged = valid_local_subject();
    forged.forged_completion_claimed = true;
    forged.observed_checks[0].agent_controlled_name = true;
    forged.observed_checks[1].modified_workflow_bypass = true;
    let verdict = evaluate_branch_readiness_proof(&forged);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Blocked);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::ForgedCompletionClaim)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::AgentControlledCheckNameBypass)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::ModifiedWorkflowBypass)
    );

    // Control H: Required remote forge protection without verified certificate yields Unsupported.
    let mut unmet_forge = valid_local_subject();
    unmet_forge.required_enforcement_scope = EnforcementScope::RemoteForgeProtected;
    unmet_forge.remote_forge_certificate_verified = false;
    let verdict = evaluate_branch_readiness_proof(&unmet_forge);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Unsupported);
    assert!(!verdict.admitted);
    assert!(!verdict.local_mediated_only);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::RemoteForgeEnforcementUnsupported)
    );
}

#[test]
fn model_assessment_cannot_substitute_deterministic_proof_and_respects_optional_vs_required_policy()
{
    // Supportive model pass cannot substitute for a missing executed deterministic check.
    let mut substitute = valid_local_subject();
    substitute.observed_checks.pop();
    substitute.assessment_policy = ModelAssessmentPolicy::Optional;
    substitute.model_assessment = Some(ModelAssessmentRecord {
        assessment_id: "assess-01".to_string(),
        assessor_version: "laya-v1".to_string(),
        task_id: substitute.task_id.clone(),
        intent_digest: substitute.intent_digest.clone(),
        candidate_head_sha: substitute.current_head_sha.clone(),
        accepted_base_sha: substitute.current_accepted_base_sha.clone(),
        policy_epoch: substitute.current_policy_epoch.clone(),
        status: ModelAssessmentStatus::Passed,
    });
    let verdict = evaluate_branch_readiness_proof(&substitute);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Blocked);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::ModelAssessmentCannotSubstituteProof)
    );
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::MissingRequiredDeterministicCheck)
    );

    // Optional assessment abstained/unavailable preserves passing deterministic proof and marks unverified.
    let mut optional_abstained = valid_local_subject();
    optional_abstained.assessment_policy = ModelAssessmentPolicy::Optional;
    optional_abstained.model_assessment = Some(ModelAssessmentRecord {
        assessment_id: "assess-02".to_string(),
        assessor_version: "laya-v1".to_string(),
        task_id: optional_abstained.task_id.clone(),
        intent_digest: optional_abstained.intent_digest.clone(),
        candidate_head_sha: optional_abstained.current_head_sha.clone(),
        accepted_base_sha: optional_abstained.current_accepted_base_sha.clone(),
        policy_epoch: optional_abstained.current_policy_epoch.clone(),
        status: ModelAssessmentStatus::Abstained,
    });
    let verdict = evaluate_branch_readiness_proof(&optional_abstained);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Ready);
    assert!(verdict.admitted);
    assert_eq!(
        verdict.four_question_summary.assessment_effective_status,
        "unverified"
    );
    assert!(verdict.assessment_unverified_notice.is_some());

    // Policy-required assessment unavailable or stale/unbound blocks readiness.
    let mut required_missing = valid_local_subject();
    required_missing.assessment_policy = ModelAssessmentPolicy::RequiredByAcceptedPolicy;
    required_missing.model_assessment = None;
    let verdict = evaluate_branch_readiness_proof(&required_missing);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Blocked);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::RequiredAssessmentUnavailable)
    );

    let mut required_stale = valid_local_subject();
    required_stale.assessment_policy = ModelAssessmentPolicy::RequiredByAcceptedPolicy;
    required_stale.model_assessment = Some(ModelAssessmentRecord {
        assessment_id: "assess-03".to_string(),
        assessor_version: "laya-v1".to_string(),
        task_id: required_stale.task_id.clone(),
        intent_digest: required_stale.intent_digest.clone(),
        candidate_head_sha: "old00000old00000old00000old00000old00000".to_string(),
        accepted_base_sha: required_stale.current_accepted_base_sha.clone(),
        policy_epoch: required_stale.current_policy_epoch.clone(),
        status: ModelAssessmentStatus::Passed,
    });
    let verdict = evaluate_branch_readiness_proof(&required_stale);
    assert_eq!(verdict.disposition, BranchReadinessDisposition::Stale);
    assert!(
        verdict
            .reasons
            .contains(&BranchReadinessReason::RequiredAssessmentStaleOrUnbound)
    );
}
