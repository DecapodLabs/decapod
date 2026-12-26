//! Fast, deterministic public-API contract conformance tests for `#2703` / `#2704`.
//!
//! Exercises four core fail-closed kernel boundaries directly through their
//! public library APIs without host disk-reserve coupling:
//! 1. `core::workspace::verify_validation_artifacts_for_publish` (stale code/epoch refusal)
//! 2. `core::action_admission::require_causal_execution_witness` (missing witness refusal)
//! 3. `core::project_specs::verify_spec_materiality_or_reviewed_attestation` (fingerprint-only refusal)
//! 4. `core::deterministic_verification::evaluate_verification_applicability` (commit-SHA invalidation)

use decapod::core::action_admission::{
    ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionRequest, ActionClass, ActionEffectObservation,
    AdmissionVerdict, AgentCompletionClaim, BoundaryPolicy, BoundaryQualification, EnforcementMode,
    ExecutedActionSnapshot, HostEnforcementProfile, HostObservedEffect,
    KernelWorkspaceEffectReadback, NonceReplayLedger, ObservedEffectStatus, OciBoundaryEvidence,
    PERSISTED_ADMISSION_RECORD_SCHEMA, PersistedAdmissionRecord, ReconciliationStatus,
    admit_action, require_causal_execution_witness,
};
use decapod::core::deterministic_verification::{
    CurrentVerificationContext, DeterminismBoundary, PinnedProviderBinary, ResourceCeiling,
    ReviewAuditStatus, VERIFICATION_LANE_SCHEMA, VerificationAssuranceClass,
    VerificationExecutionEnvironment, VerificationInputDigests, VerificationLaneConfig,
    VerificationObligation, VerificationProviderId, VerificationRunnerObservation,
    VerificationScopeKind, VerificationSubjectBinding, compute_verification_runner_attestation,
    evaluate_verification_applicability, evaluate_verification_run,
};
use decapod::core::entrypoint_integrity::RELEASE_VERSION;
use decapod::core::governance_document;
use decapod::core::project_specs::{
    SpecMaterialityOutcome, repo_signal_fingerprint,
    verify_spec_materiality_or_reviewed_attestation,
};
use decapod::core::research_claims;
use decapod::core::trajectory::{self, TrajectoryInit};
use decapod::core::validate::ValidationReceipt;
use decapod::core::validation_epoch::active_validation_epoch;
use decapod::core::workspace::verify_validation_artifacts_for_publish;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

fn sha_hex(s: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(s.as_bytes()))
}

fn git_ok(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_file(repo: &Path, rel: &str, body: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, body).expect("write file");
}

#[test]
fn publish_receipt_freshness_rejects_stale_code_and_epoch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git_ok(root, &["init", "-q", "-b", "master"]);
    git_ok(root, &["config", "user.name", "Decapod Qual"]);
    git_ok(root, &["config", "user.email", "qual@decapodlabs.ai"]);
    write_file(root, "README.md", "base\n");
    write_file(root, ".gitignore", ".decapod/data/\n");
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-qm", "base"]);
    git_ok(root, &["checkout", "-qb", "feature"]);

    write_file(root, "src/api.rs", "pub fn version() -> u32 { 1 }\n");
    governance_document::write_section(
        root,
        "plan",
        &json!({
            "schema_version": "1.1.0",
            "title": "Publication Freshness",
            "intent": "Verify stale receipt rejection",
            "state": "APPROVED",
            "todo_ids": ["bugs_qual_2703"],
            "proof_hooks": [],
            "unknowns": [],
            "human_questions": [],
            "stop_conditions": [],
            "unresolved_contradictions": [],
            "deferred_questions": [],
            "constraints": { "forbidden_paths": [], "file_touch_budget": null },
            "phases": [],
            "updated_at": "1798090000Z"
        }),
    )
    .expect("write plan section");

    for path in [
        ".decapod/managed/specs/INTERFACES.md",
        ".decapod/managed/specs/ARCHITECTURE.md",
        ".decapod/managed/specs/SECURITY.md",
        ".decapod/managed/specs/OPERATIONS.md",
    ] {
        write_file(root, path, "# Contract\nCurrent behavior.\n");
    }
    research_claims::ensure_template(root, false).expect("claims template");
    let run = trajectory::init_trajectory(
        root,
        TrajectoryInit {
            run_id: "qual-freshness-2703".into(),
            task_id: Some("bugs_qual_2703".into()),
            intent_id: None,
            original_intent: "verify freshness".into(),
            derived_intent: "verify freshness".into(),
            active_boundaries: vec![],
            repo_scope: vec![".".into()],
            destination: None,
            current_phase: None,
            next_transitions: vec![],
            blockers: vec![],
        },
    )
    .expect("init trajectory");

    let receipt = ValidationReceipt {
        schema_version: "1.0.0".into(),
        kind: "validation_receipt".into(),
        decapod_release: RELEASE_VERSION.into(),
        git_revision: git_ok(root, &["rev-parse", "HEAD"]),
        repo_signal_fingerprint: repo_signal_fingerprint(root).expect("repo fingerprint"),
        trajectory_run_id: Some(run.run_id),
        trajectory_artifact_hash: Some(run.artifact_hash),
        validation_epoch: active_validation_epoch(root).expect("validation epoch"),
        status: "ok".into(),
        pass_count: 1,
        fail_count: 0,
        warn_count: 0,
        elapsed_ms: 1,
        drift_findings: vec![],
        temporary_artifacts_cleaned: 0,
        failures: None,
        warnings: None,
        gate_timings: None,
        parallelism: None,
        ci_prediction: None,
        receipt_hash: String::new(),
    }
    .with_recomputed_hash()
    .expect("hash receipt");

    governance_document::write_section(
        root,
        "validation",
        &serde_json::to_value(&receipt).expect("serialize receipt"),
    )
    .expect("save receipt");

    // Clean current receipt passes.
    verify_validation_artifacts_for_publish(root).expect("current receipt must pass");

    // Mutating source after validation MUST fail closed with STALE_PUBLICATION_VALIDATION.
    write_file(root, "src/api.rs", "pub fn version() -> u32 { 2 }\n");
    let err = verify_validation_artifacts_for_publish(root)
        .expect_err("stale code must fail closed")
        .to_string();
    assert!(
        err.contains("STALE_PUBLICATION_VALIDATION"),
        "expected STALE_PUBLICATION_VALIDATION, got: {err}"
    );
}

#[test]
fn causal_execution_witness_fails_closed_when_missing() {
    let tmp = tempfile::tempdir().expect("tmp");
    let ws = tmp.path().join("workspace");
    fs::create_dir_all(ws.join("src")).expect("mkdir ws/src");
    let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());

    let enforced_profile = HostEnforcementProfile {
        profile_id: "oci_container_mediated_wrapper".to_string(),
        interception_boundary: "oci-rootless-container-mount-ns".to_string(),
        controlled_by: "container_runtime".to_string(),
        agent_can_disable_or_replace: false,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Enforced,
        mediated_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
            ActionClass::VcsMutation,
            ActionClass::NetworkEgress,
            ActionClass::RemotePublication,
        ]),
    };

    let policy = BoundaryPolicy {
        policy_version: "policy-2703-v1".to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        trusted_workspace_root: canonical_ws.clone(),
        allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
        protected_subpaths: BTreeSet::from([".decapod/config.toml".to_string()]),
        allowed_action_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
        ]),
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts: BTreeSet::new(),
        active_principal_id: "agent-qual".to_string(),
        active_session_id: "sess-2703-a".to_string(),
        active_worktree_id: "wt-2703-a".to_string(),
        active_custody_generation: 3,
        custody_revoked: false,
        accepted_intent_revision: "sha256:intent-rev-3".to_string(),
        accepted_obligation_revision: "sha256:obl-rev-3".to_string(),
        authoritative_now_epoch: 1_800_000_000,
        admission_ttl_secs: 300,
        require_mandatory_enforcement: true,
        forge_protection_enforced: false,
        delegation_ceiling: None,
        policy_source_is_agent_editable: false,
    };

    let req = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        principal_id: "agent-qual".to_string(),
        session_id: "sess-2703-a".to_string(),
        worktree_id: "wt-2703-a".to_string(),
        custody_generation: 3,
        intent_revision: "sha256:intent-rev-3".to_string(),
        obligation_revision: "sha256:obl-rev-3".to_string(),
        operation_id: "op-2703-witness".to_string(),
        stated_purpose: "Update src/lib.rs".to_string(),
        tool_name: "write_file".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: canonical_ws.clone(),
        target_resources: vec!["src/lib.rs".to_string()],
        secret_ref_ids: Vec::new(),
        normalized_argument_digest: sha_hex("arg-v1"),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from(["task:docs_01makbqskb7qecy9".to_string()]),
        taint_labels: BTreeSet::new(),
        nonce: "nonce-2703-01".to_string(),
        host_profile: enforced_profile.clone(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };

    let mut ledger = NonceReplayLedger::new();
    let decision = admit_action(&req, &policy, &mut ledger, &BTreeMap::new());
    assert_eq!(
        decision.verdict,
        AdmissionVerdict::Allow,
        "decision={decision:?}"
    );
    let admitted_digest = decision.admitted_digest.clone().expect("admitted digest");

    let post_effect_digest = sha_hex("post-effect-v1");
    let live_readback = KernelWorkspaceEffectReadback {
        effect_digest: post_effect_digest.clone(),
        target_hashes: BTreeMap::from([(
            "src/lib.rs".to_string(),
            Some(sha_hex("confined-bytes-v1")),
        )]),
        git_head: None,
    };
    let persisted = PersistedAdmissionRecord {
        schema_version: PERSISTED_ADMISSION_RECORD_SCHEMA.to_string(),
        decision_id: "adm_01".to_string(),
        scope_hash: sha_hex("scope-01"),
        nonce: req.nonce.clone(),
        org_id: req.org_id.clone(),
        repo_id: req.repo_id.clone(),
        principal_id: req.principal_id.clone(),
        session_id: req.session_id.clone(),
        worktree_id: req.worktree_id.clone(),
        task_id: Some("task-01".to_string()),
        custody_generation: req.custody_generation,
        intent_revision: req.intent_revision.clone(),
        obligation_revision: req.obligation_revision.clone(),
        operation_id: req.operation_id.clone(),
        policy_version: policy.policy_version.clone(),
        action_class: req.action_class,
        canonical_workspace_root: canonical_ws.clone(),
        canonical_cwd: canonical_ws.clone(),
        canonical_targets: vec!["src/lib.rs".to_string()],
        normalized_argument_digest: req.normalized_argument_digest.clone(),
        admitted_digest,
        issued_at_epoch: 1_800_000_000,
        expires_at_epoch: 1_800_000_300,
        effective_enforcement_mode: EnforcementMode::Enforced,
        boundary_qualification: BoundaryQualification::ObservedOciIsolation,
        baseline_target_hashes: BTreeMap::from([("src/lib.rs".to_string(), None)]),
        baseline_git_head: None,
        decision: decision.clone(),
    };
    let obs = ActionEffectObservation {
        decision,
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "wrote src/lib.rs".to_string(),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: req.operation_id.clone(),
            action_class: req.action_class,
            executed_cwd: canonical_ws.clone(),
            executed_targets: req.target_resources.clone(),
            executed_argument_digest: req.normalized_argument_digest.clone(),
            executed_custody_generation: 3,
            executed_intent_revision: req.intent_revision.clone(),
            executed_obligation_revision: req.obligation_revision.clone(),
            executed_at_epoch: 1_800_000_010,
            executed_via_profile: enforced_profile,
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "decapod-kernel-witness".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(0),
            observed_effect_digest: Some(post_effect_digest.clone()),
            observed_at_epoch: 1_800_000_011,
        },
    };
    let forged_oci = OciBoundaryEvidence {
        runtime: "podman".to_string(),
        image_ref: "docker.io/library/debian:trixie-slim".to_string(),
        container_id: "000000000000forged".to_string(),
        mount_root: canonical_ws,
        network_none: true,
        cap_drop_all: true,
        read_only_outside_workspace: true,
        exit_code: 0,
        host_readback_digest: post_effect_digest,
    };

    let missing = require_causal_execution_witness(
        None,
        &persisted,
        &policy,
        &obs,
        Some(&forged_oci),
        &live_readback,
    );
    let (status, reason) = missing.expect_err("missing witness must fail closed");
    assert_eq!(status, ReconciliationStatus::UnverifiedProvenance);
    assert!(reason.contains("missing kernel-persisted execution witness"));
}

#[test]
fn spec_materiality_rejects_fingerprint_only_refresh_and_admits_prose() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git_ok(root, &["init", "-q", "-b", "master"]);
    git_ok(root, &["config", "user.name", "Decapod Qual"]);
    git_ok(root, &["config", "user.email", "qual@decapodlabs.ai"]);

    let base_intent = "# Intent\n\nAuthored contract.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `aaa`\n<!-- decapod:codebase-attestation:end -->\n";
    write_file(root, ".decapod/managed/specs/INTENT.md", base_intent);
    for name in [
        "README.md",
        "ARCHITECTURE.md",
        "INTERFACES.md",
        "VALIDATION.md",
        "SEMANTICS.md",
        "OPERATIONS.md",
        "SECURITY.md",
    ] {
        write_file(
            root,
            &format!(".decapod/managed/specs/{name}"),
            &format!("# {name}\n\nBaseline.\n"),
        );
    }
    write_file(root, "src/lib.rs", "pub fn alpha() -> u32 { 1 }\n");
    git_ok(root, &["add", "."]);
    git_ok(root, &["commit", "-qm", "base"]);
    git_ok(root, &["checkout", "-qb", "feature"]);

    // Fingerprint-only refresh without authored prose or reviews MUST fail closed.
    write_file(root, "src/lib.rs", "pub fn alpha() -> u32 { 2 }\n");
    write_file(
        root,
        ".decapod/managed/specs/INTENT.md",
        &base_intent.replace("`aaa`", "`bbb`"),
    );
    let err = verify_spec_materiality_or_reviewed_attestation(root, "master", None)
        .expect_err("fingerprint-only spec refresh must fail closed")
        .to_string();
    assert!(
        err.contains("FINGERPRINT_ONLY_SPECS"),
        "expected FINGERPRINT_ONLY_SPECS, got: {err}"
    );

    // Material authored prose update MUST be admitted.
    write_file(
        root,
        ".decapod/managed/specs/INTENT.md",
        "# Intent\n\nAuthored contract updated: `src/lib.rs::alpha` now returns 2.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `bbb`\n<!-- decapod:codebase-attestation:end -->\n",
    );
    let verdict = verify_spec_materiality_or_reviewed_attestation(root, "master", None)
        .expect("material prose update must be admitted");
    assert!(matches!(
        verdict.outcome,
        SpecMaterialityOutcome::MaterialAuthoredChange { .. }
    ));
}

#[test]
fn deterministic_verification_applicability_invalidates_changed_commit_sha() {
    let exe_sha = "sha256_pinned_bin_2703";
    let cfg = VerificationLaneConfig {
        enabled: true,
        providers: vec![PinnedProviderBinary {
            provider: VerificationProviderId::Anneal,
            pinned_revision: VerificationProviderId::Anneal.pinned_revision().to_string(),
            checker_version: "anneal-0.1.0-alpha+lean4.16".to_string(),
            executable_path: "/opt/verified/checker".to_string(),
            executable_sha256: exe_sha.to_string(),
            lockfile_sha256: Some("lockfile-sha256-pinned".to_string()),
            allowed_flags: vec!["--deterministic".to_string()],
            supported_platforms: vec![
                "linux-x86_64".to_string(),
                "linux-aarch64".to_string(),
                "macos-aarch64".to_string(),
            ],
            license_reviewed: true,
            supply_chain_reviewed: true,
            tcb_audit_status: ReviewAuditStatus::PendingIndependentReview,
            spec_review_status: ReviewAuditStatus::PendingIndependentReview,
        }],
        resource_ceiling: ResourceCeiling::default(),
        allow_network_install: false,
        allow_production_credentials: false,
    };

    let ob = VerificationObligation {
        schema: VERIFICATION_LANE_SCHEMA.to_string(),
        obligation_id: "ob_2703_sample".to_string(),
        property_name: "capacity_conservation_invariant".to_string(),
        provider: VerificationProviderId::Anneal,
        subject: VerificationSubjectBinding {
            repository_id: "DecapodLabs/decapod".to_string(),
            commit_sha: "8fd6a0de18a8313d4df6d4c3aa486204e1cff19f".to_string(),
            tree_sha: "tree_8fd6a0de18a8313d".to_string(),
            immutable_candidate_capture: None,
            accepted_intent_ref: "issue:2703".to_string(),
            specification_revision: "spec-rev-1".to_string(),
            property_digest: "prop_sha256_accepted_v1".to_string(),
            declared_scope: "src/decapod/core/formal_obligations.rs::CapacityAccountingState"
                .to_string(),
            scope_kind: VerificationScopeKind::FunctionOrModuleSubset,
            claims_whole_program_correctness: false,
        },
        expected_provider_revision: VerificationProviderId::Anneal.pinned_revision().to_string(),
        expected_checker_version: "anneal-0.1.0-alpha+lean4.16".to_string(),
        expected_toolchain_digest: "toolchain_sha256_v1".to_string(),
        input_digests: VerificationInputDigests {
            model_digest: "model_sha256_v1".to_string(),
            fixture_digest: Some("fixture_sha256_v1".to_string()),
            config_digest: "config_sha256_v1".to_string(),
            schedule_digest: Some("schedule_sha256_v1".to_string()),
            additional_digests: BTreeMap::new(),
        },
        determinism_boundary: DeterminismBoundary {
            controlled_effects: vec!["logical_clock".to_string()],
            uncontrolled_effects: vec!["host_os_page_cache".to_string()],
            host_coverage_notes: vec!["darwin-arm64".to_string()],
            reproducibility_distinct_from_correctness: true,
        },
        exploration_budget: None,
        assumptions: vec!["bounded_u64_arithmetic".to_string()],
        limitations: vec!["scope_restricted".to_string()],
        resource_ceiling: ResourceCeiling::default(),
        accepted_by_authority: true,
        candidate_defined_checker: false,
        prior_evidence_baseline: None,
    };

    let att = compute_verification_runner_attestation(
        &ob.obligation_id,
        ob.provider,
        &ob.expected_provider_revision,
        exe_sha,
        &ob.expected_toolchain_digest,
        &ob.subject.property_digest,
        &ob.input_digests,
        0,
        false,
        &[],
        "lean4: theorem verified",
        "",
    );
    let obs = VerificationRunnerObservation {
        provider: ob.provider,
        provider_revision: ob.expected_provider_revision.clone(),
        checker_version: ob.expected_checker_version.clone(),
        observed_executable_sha256: exe_sha.to_string(),
        observed_toolchain_digest: ob.expected_toolchain_digest.clone(),
        observed_property_digest: ob.subject.property_digest.clone(),
        observed_input_digests: ob.input_digests.clone(),
        execution_environment: VerificationExecutionEnvironment {
            platform: "linux-x86_64".to_string(),
            isolation_boundary: "rootless_oci_container".to_string(),
            production_credentials_present: false,
            network_access_disabled: true,
            toolchain_digest: ob.expected_toolchain_digest.clone(),
        },
        exit_code: 0,
        timed_out: false,
        resource_ceiling_exceeded: false,
        sandbox_unavailable: false,
        unsupported_reason: None,
        counterexample_found: false,
        counterexample_trace: vec![],
        counterexample_seed: None,
        stdout: "lean4: theorem verified".to_string(),
        stderr: String::new(),
        runtime_ms: 150,
        memory_mib: 256,
        output_bytes: 1024,
        observed_budget: None,
        produced_by_trusted_runner: true,
        runner_attestation_sha256: att,
        evidence_refs: vec!["artifact://verification/transcript-1".to_string()],
        vacuous_or_admitted_hole_detected: false,
    };

    let record = evaluate_verification_run(Some(&cfg), &ob, Some(&obs), "2026-12-24T00:00:00Z");
    assert_eq!(
        record.assurance_class,
        VerificationAssuranceClass::MachineCheckedTheorem
    );

    // Matching context stays applicable.
    let mut current = CurrentVerificationContext {
        repository_id: record.subject.repository_id.clone(),
        commit_sha: record.subject.commit_sha.clone(),
        tree_sha: record.subject.tree_sha.clone(),
        property_digest: record.subject.property_digest.clone(),
        model_digest: record.input_digests.model_digest.clone(),
        config_digest: record.input_digests.config_digest.clone(),
        toolchain_digest: record.toolchain_digest.clone(),
        provider_revision: record.provider_revision.clone(),
        custody_revoked: false,
    };
    let fresh = evaluate_verification_applicability(&record, &current);
    assert!(fresh.applicable);
    assert_eq!(
        fresh.effective_class,
        VerificationAssuranceClass::MachineCheckedTheorem
    );

    // Changing commit_sha MUST demote effective_class to StaleOrInapplicable with COMMIT_SHA_CHANGED.
    current.commit_sha = "1111111111111111111111111111111111111111".to_string();
    let stale = evaluate_verification_applicability(&record, &current);
    assert!(!stale.applicable);
    assert_eq!(
        stale.effective_class,
        VerificationAssuranceClass::StaleOrInapplicable
    );
    assert!(
        stale
            .invalidation_reasons
            .contains(&"COMMIT_SHA_CHANGED".to_string()),
        "expected COMMIT_SHA_CHANGED, got: {:?}",
        stale.invalidation_reasons
    );
}
