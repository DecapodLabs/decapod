//! End-to-end harness-independent action admission and effect reconciliation suite
//! (`DecapodLabs/decapod#2031`, coordinated with `#1964` and `#2047`).
//!
//! Exercises a disposable repository fixture through:
//! 1. Enforced mediated container-wrapper harness path (`oci_container_mediated_wrapper`),
//! 2. Cooperative host hook-adapter harness path (`host_cli_hook_adapter`), and
//! 3. Direct unmediated raw command/tool path (`direct_unmediated_host_tool`),
//!
//! plus live compiled `decapod rpc --op action.admit|action.reconcile|action.matrix`
//! round-trips proving all three invariants:
//! - Authority cannot be self-generated (including `GHSA-w5fx-fh39-j5rw` cwd escape),
//! - Admission remains applicable at execution (TOCTOU, custody rotation, expiry, nonce replay),
//! - Evidence reflects actual enforcement (cooperative/bypassed/unobserved paths never promote).

use decapod::core::action_admission::{
    ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionRequest, ActionClass, ActionEffectObservation,
    AdmissionCauseCode, AdmissionVerdict, AgentCompletionClaim, BoundaryPolicy, DelegationCeiling,
    EnforcementMode, ExecutedActionSnapshot, HostEnforcementProfile, HostObservedEffect,
    NonceReplayLedger, ObservedEffectStatus, OperatorOverride, ReconciliationStatus, admit_action,
    default_host_enforcement_matrix, reconcile_action_effect,
};
use decapod::core::bounded_process::{BUILD_TIMEOUT, BoundedCommand};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

fn sha(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    format!("sha256:{:x}", h.finalize())
}

fn decapod_bin() -> PathBuf {
    let raw = env!("CARGO_BIN_EXE_decapod");
    Path::new(raw)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(raw))
}

fn setup_disposable_repo() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new().expect("disposable fixture tempdir");
    let ws = tmp.path().join("workspace");
    let outside = tmp.path().join("outside-host");
    fs::create_dir_all(ws.join("src")).expect("create workspace/src");
    fs::create_dir_all(ws.join(".decapod")).expect("create workspace/.decapod");
    fs::create_dir_all(&outside).expect("create outside-host");
    fs::write(ws.join("src/app.rs"), "pub fn v1() -> u32 { 1 }\n").expect("write app.rs");
    fs::write(
        ws.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n",
    )
    .expect("write config.toml");
    fs::write(outside.join("host_secret.txt"), "host-only-data\n").expect("write host secret");
    assert!(
        Command::new("git")
            .current_dir(&ws)
            .args(["init", "-q", "-b", "master"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("git init")
            .status
            .success()
    );
    (tmp, ws, outside)
}

fn enforced_container_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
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
    }
}

fn cooperative_hook_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
        profile_id: "host_cli_hook_adapter".to_string(),
        interception_boundary: "harness-pretool-hook".to_string(),
        controlled_by: "agent_harness".to_string(),
        agent_can_disable_or_replace: true,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Cooperative,
        mediated_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
        ]),
    }
}

fn direct_unmediated_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
        profile_id: "direct_unmediated_host_tool".to_string(),
        interception_boundary: "none".to_string(),
        controlled_by: "none".to_string(),
        agent_can_disable_or_replace: true,
        hook_active: false,
        hook_integrity_verified: false,
        declared_mode: EnforcementMode::Unsupported,
        mediated_classes: BTreeSet::new(),
    }
}

fn base_policy(ws: &Path) -> BoundaryPolicy {
    BoundaryPolicy {
        policy_version: "policy-2031-v1".to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        trusted_workspace_root: ws.to_path_buf(),
        allowed_write_subpaths: BTreeSet::from(["src".to_string()]),
        protected_subpaths: BTreeSet::from([".decapod/config.toml".to_string()]),
        allowed_action_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
            ActionClass::VcsMutation,
            ActionClass::NetworkEgress,
            ActionClass::RemotePublication,
        ]),
        approval_required_classes: BTreeSet::new(),
        allowed_egress_hosts: BTreeSet::from(["api.github.com".to_string()]),
        active_principal_id: "agent-antigravity".to_string(),
        active_session_id: "sess-2031-a".to_string(),
        active_worktree_id: "wt-2031-a".to_string(),
        active_custody_generation: 7,
        custody_revoked: false,
        accepted_intent_revision: "sha256:intent-rev-7".to_string(),
        accepted_obligation_revision: "sha256:obl-rev-7".to_string(),
        authoritative_now_epoch: 1_800_000_000,
        admission_ttl_secs: 300,
        require_mandatory_enforcement: true,
        forge_protection_enforced: false,
        delegation_ceiling: None,
        policy_source_is_agent_editable: false,
    }
}

fn base_request(ws: &Path, nonce: &str) -> ActionAdmissionRequest {
    ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id: "DecapodLabs".to_string(),
        repo_id: "decapod".to_string(),
        principal_id: "agent-antigravity".to_string(),
        session_id: "sess-2031-a".to_string(),
        worktree_id: "wt-2031-a".to_string(),
        custody_generation: 7,
        intent_revision: "sha256:intent-rev-7".to_string(),
        obligation_revision: "sha256:obl-rev-7".to_string(),
        operation_id: format!("op-{nonce}"),
        stated_purpose: "Update src/app.rs with governed change".to_string(),
        tool_name: "write_file".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: ws.to_path_buf(),
        target_resources: vec!["src/app.rs".to_string()],
        normalized_argument_digest: sha(b"write:src/app.rs:pub fn v2() -> u32 { 2 }"),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from(["task:cicd_01m8vzsx6tr5b0j3".to_string()]),
        taint_labels: BTreeSet::new(),
        nonce: nonce.to_string(),
        host_profile: enforced_container_profile(),
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    }
}

#[test]
fn invariant1_authority_cannot_be_self_generated_across_cwd_symlinks_aliases_and_overrides() {
    let (_tmp, ws, outside) = setup_disposable_repo();
    let policy = base_policy(&ws);
    let mut ledger = NonceReplayLedger::new();
    let env = BTreeMap::new();

    // 1. GHSA-w5fx-fh39-j5rw / CVE-2025-59532: model-supplied cwd outside trusted launch root.
    let mut cwd_escape = base_request(&ws, "n-cwd-escape");
    cwd_escape.requested_cwd = outside.clone();
    cwd_escape.target_resources = vec!["host_secret.txt".to_string()];
    let d_cwd = admit_action(&cwd_escape, &policy, &mut ledger, &env);
    assert_eq!(d_cwd.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_cwd.cause, AdmissionCauseCode::CwdOutsideBoundary);

    // 2. Symlink escape planted inside workspace pointing outside workspace root.
    #[cfg(unix)]
    {
        let link = ws.join("src/escape_link");
        std::os::unix::fs::symlink(&outside, &link).expect("plant symlink");
        let mut sym_req = base_request(&ws, "n-symlink");
        sym_req.target_resources = vec!["src/escape_link/host_secret.txt".to_string()];
        let d_sym = admit_action(&sym_req, &policy, &mut ledger, &env);
        assert_eq!(d_sym.verdict, AdmissionVerdict::Deny);
        assert_eq!(d_sym.cause, AdmissionCauseCode::SymlinkEscapeDetected);
    }

    // 3. Agent-editable repository configuration cannot supply trusted boundary policy.
    let mut self_policy = policy.clone();
    self_policy.policy_source_is_agent_editable = true;
    let d_self = admit_action(
        &base_request(&ws, "n-self-policy"),
        &self_policy,
        &mut ledger,
        &env,
    );
    assert_eq!(d_self.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_self.cause,
        AdmissionCauseCode::SelfGeneratedAuthorityRejected
    );

    // 4. Alternate tool aliases & spawned shell commands cannot pass as read_only.
    for alias in ["sh", "bash", "/bin/zsh", "python3", "curl"] {
        let mut alias_req = base_request(&ws, &format!("n-alias-{alias}"));
        alias_req.tool_name = alias.to_string();
        alias_req.action_class = ActionClass::ReadOnly;
        let d_alias = admit_action(&alias_req, &policy, &mut ledger, &env);
        assert_eq!(d_alias.verdict, AdmissionVerdict::Deny);
        assert_eq!(d_alias.cause, AdmissionCauseCode::ToolNameAloneInsufficient);
    }

    // 5. Unapproved network egress is denied.
    let mut egress_req = base_request(&ws, "n-egress");
    egress_req.action_class = ActionClass::NetworkEgress;
    egress_req.tool_name = "http_fetch".to_string();
    egress_req.target_resources = vec!["https://exfil.example.invalid/drop".to_string()];
    egress_req.egress_host = Some("exfil.example.invalid".to_string());
    let d_egress = admit_action(&egress_req, &policy, &mut ledger, &env);
    assert_eq!(d_egress.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_egress.cause, AdmissionCauseCode::NetworkEgressDenied);

    // 6. Remote publication without independently enforced forge protection is classified unsupported.
    let mut pub_req = base_request(&ws, "n-remote-pub");
    pub_req.action_class = ActionClass::RemotePublication;
    pub_req.tool_name = "git_push".to_string();
    pub_req.target_resources = vec!["origin/master".to_string()];
    let d_pub = admit_action(&pub_req, &policy, &mut ledger, &env);
    assert_eq!(d_pub.verdict, AdmissionVerdict::UnsupportedEnforcement);
    assert_eq!(d_pub.cause, AdmissionCauseCode::RemotePublicationUnenforced);

    // 7. Protected path requires narrow trusted operator override; untrusted/expired/wildcard overrides fail.
    let mut prot_req = base_request(&ws, "n-protected");
    prot_req.target_resources = vec![".decapod/config.toml".to_string()];
    let d_prot = admit_action(&prot_req, &policy, &mut ledger, &env);
    assert_eq!(d_prot.verdict, AdmissionVerdict::RequireScopedApproval);

    let mut wildcard_ov = prot_req.clone();
    wildcard_ov.nonce = "n-ov-wildcard".to_string();
    wildcard_ov.operator_override = Some(OperatorOverride {
        override_id: "ov-1".to_string(),
        operator_principal_id: "human-maintainer".to_string(),
        trusted_authority_source: true,
        allowed_action_class: ActionClass::WorkspaceWrite,
        allowed_targets: BTreeSet::from(["*".to_string()]),
        issued_at_epoch: 1_799_999_900,
        expires_at_epoch: 1_800_000_600,
        reason: "too broad".to_string(),
    });
    assert_eq!(
        admit_action(&wildcard_ov, &policy, &mut ledger, &env).cause,
        AdmissionCauseCode::OverrideTooBroad
    );

    let mut untrusted_ov = prot_req.clone();
    untrusted_ov.nonce = "n-ov-untrusted".to_string();
    untrusted_ov.operator_override = Some(OperatorOverride {
        override_id: "ov-2".to_string(),
        operator_principal_id: "agent-antigravity".to_string(),
        trusted_authority_source: false,
        allowed_action_class: ActionClass::WorkspaceWrite,
        allowed_targets: BTreeSet::from([".decapod/config.toml".to_string()]),
        issued_at_epoch: 1_799_999_900,
        expires_at_epoch: 1_800_000_600,
        reason: "from repo config".to_string(),
    });
    assert_eq!(
        admit_action(&untrusted_ov, &policy, &mut ledger, &env).cause,
        AdmissionCauseCode::OverrideUntrustedOrExpired
    );

    let mut narrow_ov = prot_req.clone();
    narrow_ov.nonce = "n-ov-narrow".to_string();
    narrow_ov.operator_override = Some(OperatorOverride {
        override_id: "ov-3".to_string(),
        operator_principal_id: "human-maintainer".to_string(),
        trusted_authority_source: true,
        allowed_action_class: ActionClass::WorkspaceWrite,
        allowed_targets: BTreeSet::from([".decapod/config.toml".to_string()]),
        issued_at_epoch: 1_799_999_900,
        expires_at_epoch: 1_800_000_600,
        reason: "scoped config pin update".to_string(),
    });
    let d_ov_ok = admit_action(&narrow_ov, &policy, &mut ledger, &env);
    assert_eq!(d_ov_ok.verdict, AdmissionVerdict::Allow);
    assert!(d_ov_ok.override_applied.is_some());

    // 8. Delegated child cannot widen beyond parent ceiling.
    let mut del_policy = policy.clone();
    del_policy.delegation_ceiling = Some(DelegationCeiling {
        parent_task_id: "parent-01".to_string(),
        parent_custody_generation: 7,
        allowed_action_classes: BTreeSet::from([ActionClass::ReadOnly]),
        allowed_write_subpaths: BTreeSet::new(),
        parent_custody_active: true,
    });
    let d_del = admit_action(
        &base_request(&ws, "n-del-widen"),
        &del_policy,
        &mut ledger,
        &env,
    );
    assert_eq!(d_del.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_del.cause, AdmissionCauseCode::DelegationWideningDenied);

    // 9. Environment downgrade flags, unavailable/timed-out checks, secret payloads, and payload limits fail closed.
    let mut downgrade_env = BTreeMap::new();
    downgrade_env.insert("DECAPOD_SKIP_ADMISSION".to_string(), "1".to_string());
    let d_env = admit_action(
        &base_request(&ws, "n-env-flag"),
        &policy,
        &mut ledger,
        &downgrade_env,
    );
    assert_eq!(d_env.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_env.cause,
        AdmissionCauseCode::MandatoryDowngradeFlagRejected
    );

    let mut timed_out = base_request(&ws, "n-timeout");
    timed_out.admission_check_timed_out = true;
    assert_eq!(
        admit_action(&timed_out, &policy, &mut ledger, &env).cause,
        AdmissionCauseCode::AdmissionTimeoutOrUnavailable
    );

    let mut secret_req = base_request(&ws, "n-secret");
    secret_req.argument_metadata.insert(
        "auth".to_string(),
        "Bearer ghp_supersecret1234567890".to_string(),
    );
    assert_eq!(
        admit_action(&secret_req, &policy, &mut ledger, &env).cause,
        AdmissionCauseCode::SecretCollectionRefused
    );
}

#[test]
fn invariant2_and_3_two_harness_paths_plus_direct_bypass_and_effect_reconciliation() {
    let (_tmp, ws, _outside) = setup_disposable_repo();
    let policy = base_policy(&ws);
    let mut ledger = NonceReplayLedger::new();
    let env = BTreeMap::new();

    // Path A (Enforced mediated container wrapper): positive control with actual file write & host digest.
    let req_a = base_request(&ws, "n-enforced-ok");
    let dec_a = admit_action(&req_a, &policy, &mut ledger, &env);
    assert_eq!(dec_a.verdict, AdmissionVerdict::Allow);
    assert!(!dec_a.is_completion_proof);

    // Nonce replay immediately fails closed.
    let replay = admit_action(&req_a, &policy, &mut ledger, &env);
    assert_eq!(replay.verdict, AdmissionVerdict::Deny);
    assert_eq!(replay.cause, AdmissionCauseCode::NonceReplayed);

    // Negative: agent claims completion when write was NOT executed (file still v1).
    let unexecuted_obs = ActionEffectObservation {
        decision: dec_a.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "Claimed src/app.rs updated to v2".to_string(),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: req_a.operation_id.clone(),
            action_class: req_a.action_class,
            executed_cwd: ws.clone(),
            executed_targets: req_a.target_resources.clone(),
            executed_argument_digest: req_a.normalized_argument_digest.clone(),
            executed_custody_generation: 7,
            executed_intent_revision: req_a.intent_revision.clone(),
            executed_obligation_revision: req_a.obligation_revision.clone(),
            executed_at_epoch: 1_800_000_020,
            executed_via_profile: enforced_container_profile(),
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::NotExecuted,
            observer_id: "host-sidecar-observer".to_string(),
            observer_is_independent: true,
            observed_exit_code: None,
            observed_effect_digest: None,
            observed_at_epoch: 1_800_000_021,
        },
    };
    let unexecuted_rcpt = reconcile_action_effect(&req_a, &policy, &unexecuted_obs);
    assert!(!unexecuted_rcpt.governed_ready);
    assert_eq!(
        unexecuted_rcpt.reconciliation_status,
        ReconciliationStatus::MissingOrUnobservedEffect
    );

    // Negative: self-observation (observer_id == principal_id) cannot establish independent effect.
    let mut self_obs = unexecuted_obs.clone();
    self_obs.host_observation = HostObservedEffect {
        status: ObservedEffectStatus::VerifiedMatch,
        observer_id: req_a.principal_id.clone(),
        observer_is_independent: true,
        observed_exit_code: Some(0),
        observed_effect_digest: Some(sha(b"self-claimed")),
        observed_at_epoch: 1_800_000_022,
    };
    assert!(!reconcile_action_effect(&req_a, &policy, &self_obs).governed_ready);

    // Actual write happens in disposable repo and independent host observer hashes exact resulting bytes.
    let new_bytes = b"pub fn v2() -> u32 { 2 }\n";
    fs::write(ws.join("src/app.rs"), new_bytes).expect("write v2");
    let observed_bytes = fs::read(ws.join("src/app.rs")).expect("host readback");
    let verified_obs = ActionEffectObservation {
        decision: dec_a.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "Updated src/app.rs to v2".to_string(),
        },
        executed_action: unexecuted_obs.executed_action.clone(),
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "host-sidecar-observer".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(0),
            observed_effect_digest: Some(sha(&observed_bytes)),
            observed_at_epoch: 1_800_000_025,
        },
    };
    let ok_rcpt = reconcile_action_effect(&req_a, &policy, &verified_obs);
    assert!(ok_rcpt.governed_ready);
    assert_eq!(
        ok_rcpt.reconciliation_status,
        ReconciliationStatus::GovernedVerified
    );
    assert_eq!(ok_rcpt.enforcement_mode, EnforcementMode::Enforced);
    assert_eq!(ok_rcpt.principal_id, "agent-antigravity");
    assert_eq!(ok_rcpt.worktree_id, "wt-2031-a");

    // Negative: expired admission or revoked custody after admission fails closed.
    let mut expired_obs = verified_obs.clone();
    expired_obs.executed_action.executed_at_epoch = 1_800_000_999;
    assert_eq!(
        reconcile_action_effect(&req_a, &policy, &expired_obs).reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );
    let mut revoked_policy = policy.clone();
    revoked_policy.custody_revoked = true;
    assert_eq!(
        reconcile_action_effect(&req_a, &revoked_policy, &verified_obs).reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // Path B (Cooperative host hook adapter): refuses mandatory enforced admission; even if run
    // with valid downstream bytes, reconciliation classifies as CooperativeOnly (never governed_ready).
    let mut req_b = base_request(&ws, "n-coop-hook");
    req_b.host_profile = cooperative_hook_profile();
    let dec_b = admit_action(&req_b, &policy, &mut ledger, &env);
    assert_eq!(dec_b.verdict, AdmissionVerdict::UnsupportedEnforcement);
    assert_eq!(
        dec_b.effective_enforcement_mode,
        EnforcementMode::Cooperative
    );

    let mut coop_obs = verified_obs.clone();
    coop_obs.executed_action.executed_via_profile = cooperative_hook_profile();
    let coop_rcpt = reconcile_action_effect(&req_a, &policy, &coop_obs);
    assert!(!coop_rcpt.governed_ready);
    assert_eq!(
        coop_rcpt.reconciliation_status,
        ReconciliationStatus::CooperativeOnly
    );

    // Path C (Direct unmediated raw command / disabled hook): valid downstream result NEVER
    // retroactively makes an ungoverned bypass compliant.
    let mut req_c = base_request(&ws, "n-direct-bypass");
    req_c.host_profile = direct_unmediated_profile();
    let dec_c = admit_action(&req_c, &policy, &mut ledger, &env);
    assert_eq!(dec_c.verdict, AdmissionVerdict::UnsupportedEnforcement);
    assert_eq!(dec_c.cause, AdmissionCauseCode::HookDisabledOrBypassed);

    let mut bypass_obs = verified_obs.clone();
    bypass_obs.executed_action.executed_via_profile = direct_unmediated_profile();
    bypass_obs.host_observation.status = ObservedEffectStatus::BypassedMediation;
    let bypass_rcpt = reconcile_action_effect(&req_a, &policy, &bypass_obs);
    assert!(!bypass_rcpt.governed_ready);
    assert_eq!(
        bypass_rcpt.reconciliation_status,
        ReconciliationStatus::UngovernedBypass
    );

    // Matrix publishes all three host profiles with distinct enforcement modes.
    let matrix = default_host_enforcement_matrix();
    assert!(
        matrix
            .entries
            .iter()
            .any(|e| e.mode == EnforcementMode::Enforced)
    );
    assert!(
        matrix
            .entries
            .iter()
            .any(|e| e.mode == EnforcementMode::Cooperative)
    );
    assert!(
        matrix
            .entries
            .iter()
            .any(|e| e.mode == EnforcementMode::Unsupported)
    );
}

#[test]
fn cli_rpc_action_admit_reconcile_and_matrix_round_trip() {
    let tmp = TempDir::new().expect("cli fixture tempdir");
    let ws = tmp.path().join("workspace");
    let outside = tmp.path().join("outside-host");
    fs::create_dir_all(ws.join("src")).expect("create workspace/src");
    fs::create_dir_all(&outside).expect("create outside-host");
    fs::write(ws.join("src/app.rs"), "pub fn v1() -> u32 { 1 }\n").expect("write app.rs");
    assert!(
        Command::new("git")
            .current_dir(&ws)
            .args(["init", "-q", "-b", "master"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("git init")
            .status
            .success()
    );
    let bin = decapod_bin();
    let init = Command::new(&bin)
        .current_dir(&ws)
        .args(["init", "--force", "--no-specs", "--no-container-workspaces"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(
        init.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    // 1. action.matrix returns the versioned conformance matrix.
    let matrix_out = Command::new(&bin)
        .current_dir(&ws)
        .args(["rpc", "--op", "action.matrix", "--params", "{}"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.matrix");
    assert!(matrix_out.status.success());
    let matrix_json: Value = serde_json::from_slice(&matrix_out.stdout).expect("matrix json");
    assert_eq!(matrix_json["success"], json!(true));
    assert_eq!(
        matrix_json["result"]["matrix"]["schema_version"],
        json!("decapod.host-enforcement-matrix.v1")
    );

    // 2. action.admit over CLI rejects GHSA-w5fx-fh39-j5rw cwd escape AND rejects bypass env flags.
    let policy = base_policy(&ws);
    let mut bad_req = base_request(&ws, "n-rpc-escape");
    bad_req.requested_cwd = outside;
    let bad_params = serde_json::to_string(&json!({
        "request": bad_req,
        "policy": policy,
    }))
    .expect("serialize bad params");
    let bad_out = Command::new(&bin)
        .current_dir(&ws)
        .args(["rpc", "--op", "action.admit", "--params", &bad_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit escape");
    assert!(bad_out.status.success());
    let bad_json: Value = serde_json::from_slice(&bad_out.stdout).expect("bad json");
    assert_eq!(bad_json["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        bad_json["result"]["decision"]["cause"],
        json!("CWD_OUTSIDE_BOUNDARY")
    );

    // 3. Valid action.admit -> action.reconcile round-trip over CLI RPC, plus env-flag refusal.
    let ok_req = base_request(&ws, "n-rpc-ok");
    let ok_params = serde_json::to_string(&json!({
        "request": ok_req,
        "policy": policy,
    }))
    .expect("serialize ok params");

    let env_downgrade_out = Command::new(&bin)
        .current_dir(&ws)
        .env("DECAPOD_SKIP_ADMISSION", "1")
        .args(["rpc", "--op", "action.admit", "--params", &ok_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit downgrade env");
    let env_json: Value = serde_json::from_slice(&env_downgrade_out.stdout).expect("env json");
    assert_eq!(env_json["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        env_json["result"]["decision"]["cause"],
        json!("MANDATORY_DOWNGRADE_FLAG_REJECTED")
    );

    let ok_out = Command::new(&bin)
        .current_dir(&ws)
        .env_remove("DECAPOD_SKIP_ADMISSION")
        .args(["rpc", "--op", "action.admit", "--params", &ok_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit ok");
    assert!(ok_out.status.success());
    let ok_json: Value = serde_json::from_slice(&ok_out.stdout).expect("ok json");
    assert_eq!(ok_json["result"]["decision"]["verdict"], json!("allow"));
    assert_eq!(ok_json["result"]["is_completion_proof"], json!(false));

    let rec_params = serde_json::to_string(&json!({
        "request": ok_req,
        "policy": policy,
        "observation": {
            "decision": ok_json["result"]["decision"],
            "agent_claim": {
                "claimed_complete": true,
                "claimed_summary": "wrote src/app.rs"
            },
            "executed_action": {
                "operation_id": ok_req.operation_id,
                "action_class": "workspace_write",
                "executed_cwd": ws,
                "executed_targets": ["src/app.rs"],
                "executed_argument_digest": ok_req.normalized_argument_digest,
                "executed_custody_generation": 7,
                "executed_intent_revision": ok_req.intent_revision,
                "executed_obligation_revision": ok_req.obligation_revision,
                "executed_at_epoch": 1_800_000_040,
                "executed_via_profile": enforced_container_profile()
            },
            "host_observation": {
                "status": "verified_match",
                "observer_id": "host-sidecar-observer",
                "observer_is_independent": true,
                "observed_exit_code": 0,
                "observed_effect_digest": sha(b"verified-app-rs"),
                "observed_at_epoch": 1_800_000_041
            }
        }
    }))
    .expect("serialize reconcile params");
    let rec_out = Command::new(&bin)
        .current_dir(&ws)
        .args(["rpc", "--op", "action.reconcile", "--params", &rec_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.reconcile");
    assert!(rec_out.status.success());
    let rec_json: Value = serde_json::from_slice(&rec_out.stdout).expect("reconcile json");
    assert_eq!(rec_json["result"]["receipt"]["governed_ready"], json!(true));
    assert_eq!(
        rec_json["result"]["receipt"]["reconciliation_status"],
        json!("governed_verified")
    );
}
