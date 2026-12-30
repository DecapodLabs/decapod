//! End-to-end harness-independent action admission, provenance qualification,
//! durable daemonless replay, and real-boundary effect reconciliation suite
//! (`DecapodLabs/decapod#2031`, coordinated with `#1964`, `#2032`, and `#2047`).
//!
//! Exercises disposable repository fixtures through:
//! 1. Real host-mediated wrapper + real rootless OCI container isolation (when an OCI runtime
//!    and locally cached base image are available) with independent host/kernel readback,
//! 2. Real cooperative host pre-tool hook adapter + hook disable / `sh -c` bypass, and
//! 3. Real direct unmediated raw `git commit` bypass,
//!
//! plus live compiled `decapod rpc --op action.admit|action.reconcile|action.matrix`
//! invocations across separate daemonless processes proving:
//! - Authority cannot be self-generated (including `GHSA-w5fx-fh39-j5rw` cwd escape and
//!   caller-forged policy/override/decision/observation inputs),
//! - Admission remains applicable at execution (durable replay in `decapod.db::request_dedupe`,
//!   live `todo` lease custody rotation, TOCTOU digest drift, expiry),
//! - Evidence reflects actual enforcement (`observed_oci_isolation` vs `observed_host_mediated`
//!   vs `cooperative_adapter_only` vs `simulated_profile` vs `unmediated_bypass`).

use decapod::core::action_admission::{
    ACTION_ADMISSION_REQUEST_SCHEMA, ActionAdmissionRequest, ActionClass, ActionEffectObservation,
    AdmissionCauseCode, AdmissionVerdict, AgentCompletionClaim, BOUNDARY_OBSERVABILITY_SCHEMA,
    BoundaryPolicy, ConfinedExecutionSpec, DelegationCeiling, EnforcementMode,
    ExecutedActionSnapshot, HostEnforcementProfile, HostObservedEffect, KernelCustodyContext,
    NonceReplayLedger, ObservedEffectStatus, OciBoundaryEvidence, OperatorOverride,
    RESIDUAL_TRUST_ASSUMPTIONS_SCHEMA, ReconciliationStatus, admit_action,
    admit_action_authoritative, compute_execution_spec_digest,
    compute_kernel_workspace_effect_digest, default_host_enforcement_matrix,
    derive_kernel_repo_identity, derive_kernel_worktree_id, reconcile_action_effect,
    reconcile_action_effect_authoritative, verify_oci_boundary_evidence,
};
use decapod::core::bounded_process::{BUILD_TIMEOUT, BoundedCommand};
use decapod::core::pq_archival_seal::{
    ArchivalRenewalReason, ClassicalSignatureAlg, CurrentEnforceabilityStatus, CustodySigningKey,
    DEFAULT_RETENTION_HORIZON_YEARS, DualGitCommitAnchor, FreshnessObservation,
    GovernanceRecordKind, HistoricalPortabilityStatus, HybridCustodySuite,
    ObservedEnforcementLayerState, OfflineTrustPolicy, PostQuantumKemAlg, PostQuantumSignatureAlg,
    PublishAttestationInput, ScopeConflictStatus, VerificationLayerState,
    adjudicate_conflicting_issuers, adjudicate_freshness_operation,
    append_archival_renewal_with_governance, create_archival_custody_seal,
    issue_authority_succession_certificate, publish_federated_attestation,
    sign_archival_governance_record, sign_issuer_policy_statement, verify_archival_seal_offline,
};
use decapod::core::store::{Store, StoreKind};
use decapod::plugins::policy as decapod_policy;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};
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

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_800_000_000)
}

fn parse_last_json_object(stdout: &[u8]) -> Value {
    let raw = String::from_utf8_lossy(stdout);
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return v;
    }
    if let Some(idx) = trimmed.rfind("\n{")
        && let Ok(v) = serde_json::from_str::<Value>(&trimmed[idx + 1..])
    {
        return v;
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.starts_with('{')
            && let Ok(v) = serde_json::from_str::<Value>(candidate)
        {
            return v;
        }
    }
    panic!("expected JSON object in stdout, got:\n{raw}");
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

struct AuthoritativeRepoFixture {
    _tmp: TempDir,
    ws: PathBuf,
    outside: PathBuf,
    xdg: PathBuf,
    agent_id: String,
    session_token: String,
    task_id: String,
    org_id: String,
    repo_id: String,
    worktree_id: String,
    intent_revision: String,
    obligation_revision: String,
    custody_generation: u64,
}

fn read_isolated_session_token(xdg: &Path, ws: &Path, agent_id: &str) -> String {
    let canonical = fs::canonicalize(ws).unwrap_or_else(|_| ws.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let scope = format!("{:x}", hasher.finalize());
    let sessions_dir = xdg.join("decapod").join("sessions").join(scope);
    let entries = fs::read_dir(&sessions_dir).unwrap_or_else(|e| {
        panic!(
            "expected isolated session dir {}: {e}",
            sessions_dir.display()
        )
    });
    for entry in entries.flatten() {
        if entry.path().extension().and_then(|s| s.to_str()) == Some("json")
            && let Ok(raw) = fs::read_to_string(entry.path())
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && val["agent_id"].as_str() == Some(agent_id)
            && let Some(tok) = val["token"].as_str()
        {
            return tok.to_string();
        }
    }
    panic!(
        "could not locate active session token for '{agent_id}' under {}",
        sessions_dir.display()
    );
}

fn setup_authoritative_decapod_repo() -> AuthoritativeRepoFixture {
    let tmp = TempDir::new().expect("authoritative fixture tempdir");
    let ws = tmp.path().join("workspace");
    let outside = tmp.path().join("outside-host");
    let xdg = tmp.path().join("xdg-config");
    fs::create_dir_all(ws.join("src")).expect("create workspace/src");
    fs::create_dir_all(&outside).expect("create outside-host");
    fs::create_dir_all(&xdg).expect("create xdg-config");
    #[cfg(unix)]
    if let Some(home) = std::env::var_os("HOME") {
        let host_containers = PathBuf::from(home).join(".config").join("containers");
        if host_containers.exists() {
            let _ = std::os::unix::fs::symlink(&host_containers, xdg.join("containers"));
        }
    }
    fs::write(ws.join("src/app.rs"), "pub fn v1() -> u32 { 1 }\n").expect("write app.rs");
    fs::write(outside.join("host_secret.txt"), "host-only-data\n").expect("write host secret");

    for args in [
        &["init", "-q", "-b", "master"][..],
        &["config", "user.name", "Test Operator"][..],
        &["config", "user.email", "test@decapodlabs.invalid"][..],
        &["add", "src/app.rs"][..],
        &["commit", "-q", "-m", "seed disposable fixture"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("git setup");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let bin = decapod_bin();
    let agent_id = "agent-antigravity".to_string();

    let init = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args([
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(
        init.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    // Move onto a non-protected workbranch (preserving root protected-branch isolation).
    let branch_out = Command::new("git")
        .current_dir(&ws)
        .args(["checkout", "-q", "-b", "agent/agent-antigravity/work-2031"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("git checkout workbranch");
    assert!(branch_out.status.success());

    let sess = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["session", "acquire"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod session acquire");
    assert!(
        sess.status.success(),
        "session acquire failed: stdout={} stderr={}",
        String::from_utf8_lossy(&sess.stdout),
        String::from_utf8_lossy(&sess.stderr)
    );

    let add_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args([
            "todo",
            "add",
            "Authoritative action admission fixture task",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod todo add");
    assert!(
        add_out.status.success(),
        "todo add failed: stdout={} stderr={}",
        String::from_utf8_lossy(&add_out.stdout),
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json = parse_last_json_object(&add_out.stdout);
    let task_id = add_json["id"]
        .as_str()
        .expect("todo add returned id")
        .to_string();

    let claim_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &task_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod todo claim");
    assert!(
        claim_out.status.success(),
        "todo claim failed: stdout={} stderr={}",
        String::from_utf8_lossy(&claim_out.stdout),
        String::from_utf8_lossy(&claim_out.stderr)
    );
    let claim_json = parse_last_json_object(&claim_out.stdout);
    let custody_generation = claim_json["result"]["lease_generation"]
        .as_u64()
        .expect("lease_generation");
    let intent_revision = claim_json["result"]["intent_anchor"]
        .as_str()
        .expect("intent_anchor")
        .to_string();

    let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
    let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_ws);
    let worktree_id = derive_kernel_worktree_id(&canonical_ws);

    // Query real task revision from `todo get` so obligation_revision matches kernel derivation.
    let get_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["todo", "get", "--id", &task_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod todo get");
    assert!(get_out.status.success());
    let get_json = parse_last_json_object(&get_out.stdout);
    let task_rev = get_json["item"]["revision"]
        .as_i64()
        .or_else(|| get_json["task"]["revision"].as_i64())
        .or_else(|| get_json["revision"].as_i64())
        .expect("task revision");

    // Read the current active session token after setup CLI calls complete.
    let session_token = read_isolated_session_token(&xdg, &ws, &agent_id);

    AuthoritativeRepoFixture {
        _tmp: tmp,
        ws: canonical_ws,
        outside,
        xdg,
        agent_id,
        session_token,
        task_id,
        org_id,
        repo_id,
        worktree_id,
        intent_revision,
        obligation_revision: format!("task-rev:{task_rev}"),
        custody_generation,
    }
}

impl AuthoritativeRepoFixture {
    fn rpc_output(&self, op: &str, params: &Value) -> std::process::Output {
        let bin = decapod_bin();
        let params_str = serde_json::to_string(params).expect("serialize rpc params");
        Command::new(&bin)
            .current_dir(&self.ws)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("DECAPOD_AGENT_ID", &self.agent_id)
            .args(["rpc", "--op", op, "--params", &params_str])
            .bounded_output(BUILD_TIMEOUT)
            .unwrap_or_else(|e| panic!("rpc {op} failed to spawn: {e}"))
    }

    fn rpc(&self, op: &str, params: &Value) -> Value {
        let out = self.rpc_output(op, params);
        assert!(
            out.status.success(),
            "rpc {op} exited non-zero: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        parse_last_json_object(&out.stdout)
    }

    fn rpc_expect_err(&self, op: &str, params: &Value, expected_fragment: &str) {
        let out = self.rpc_output(op, params);
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let failed = !out.status.success()
            || serde_json::from_str::<Value>(String::from_utf8_lossy(&out.stdout).trim())
                .ok()
                .is_some_and(|v| v["success"] == json!(false));
        assert!(
            failed,
            "expected rpc {op} to fail with '{expected_fragment}', but succeeded: {combined}"
        );
        assert!(
            combined.contains(expected_fragment),
            "expected rpc {op} failure containing '{expected_fragment}', got:\n{combined}"
        );
    }

    fn request(&self, nonce: &str, profile: HostEnforcementProfile) -> ActionAdmissionRequest {
        ActionAdmissionRequest {
            schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
            org_id: self.org_id.clone(),
            repo_id: self.repo_id.clone(),
            principal_id: self.agent_id.clone(),
            session_id: self.session_token.clone(),
            worktree_id: self.worktree_id.clone(),
            custody_generation: self.custody_generation,
            intent_revision: self.intent_revision.clone(),
            obligation_revision: self.obligation_revision.clone(),
            operation_id: format!("op-{nonce}"),
            stated_purpose: "Update src/app.rs under authoritative kernel admission".to_string(),
            tool_name: "write_file".to_string(),
            action_class: ActionClass::WorkspaceWrite,
            requested_cwd: self.ws.clone(),
            target_resources: vec!["src/app.rs".to_string()],
            secret_ref_ids: Vec::new(),
            normalized_argument_digest: sha(b"write:src/app.rs:v2"),
            argument_metadata: BTreeMap::new(),
            egress_host: None,
            provenance_labels: BTreeSet::from([format!("task:{}", self.task_id)]),
            taint_labels: BTreeSet::new(),
            nonce: nonce.to_string(),
            host_profile: profile,
            operator_override: None,
            admission_check_available: true,
            admission_check_timed_out: false,
        }
    }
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

fn host_mediated_wrapper_profile() -> HostEnforcementProfile {
    HostEnforcementProfile {
        profile_id: "host_mediated_workspace_wrapper".to_string(),
        interception_boundary: "host-owned-wrapper-process".to_string(),
        controlled_by: "host_wrapper".to_string(),
        agent_can_disable_or_replace: false,
        hook_active: true,
        hook_integrity_verified: true,
        declared_mode: EnforcementMode::Enforced,
        mediated_classes: BTreeSet::from([
            ActionClass::ReadOnly,
            ActionClass::WorkspaceWrite,
            ActionClass::ProcessExec,
            ActionClass::VcsMutation,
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
        secret_ref_ids: Vec::new(),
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

fn detect_local_oci_runtime_and_image() -> Option<(String, String)> {
    for runtime in ["podman", "docker"] {
        let info = Command::new(runtime)
            .args(["info", "--format", "{{.Host.RemoteSocket.Exists}}"])
            .bounded_output(BUILD_TIMEOUT);
        let ok = info.is_ok_and(|o| o.status.success());
        if !ok {
            continue;
        }
        let imgs = Command::new(runtime)
            .args(["images", "--format", "{{.Repository}}:{{.Tag}}"])
            .bounded_output(BUILD_TIMEOUT)
            .ok()?;
        if !imgs.status.success() {
            continue;
        }
        let listing = String::from_utf8_lossy(&imgs.stdout);
        for candidate in [
            "docker.io/library/debian:trixie-slim",
            "docker.io/library/ubuntu:24.04",
            "debian:trixie-slim",
            "ubuntu:24.04",
            "alpine:latest",
        ] {
            if listing.lines().any(|line| line.trim() == candidate) {
                return Some((runtime.to_string(), candidate.to_string()));
            }
        }
    }
    None
}

#[test]
fn invariant1_authority_cannot_be_self_generated_across_cwd_symlinks_aliases_and_overrides() {
    let (_tmp, ws, outside) = setup_disposable_repo();
    let policy = base_policy(&ws);
    let mut ledger = NonceReplayLedger::new();
    let env = BTreeMap::new();

    // 1. GHSA-w5fx-fh39-j5rw / CVE-2025-59532: model-generated cwd outside trusted launch root.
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

    // 5. Unapproved network egress & tainted egress (#2032 bridge) are denied fail-closed.
    let mut egress_req = base_request(&ws, "n-egress");
    egress_req.action_class = ActionClass::NetworkEgress;
    egress_req.tool_name = "http_fetch".to_string();
    egress_req.target_resources = vec!["https://exfil.example.invalid/drop".to_string()];
    egress_req.egress_host = Some("exfil.example.invalid".to_string());
    let d_egress = admit_action(&egress_req, &policy, &mut ledger, &env);
    assert_eq!(d_egress.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_egress.cause, AdmissionCauseCode::NetworkEgressDenied);

    let mut tainted_egress = base_request(&ws, "n-tainted-egress");
    tainted_egress.action_class = ActionClass::NetworkEgress;
    tainted_egress.tool_name = "http_post".to_string();
    tainted_egress.target_resources =
        vec!["https://api.github.com/repos/DecapodLabs/decapod".to_string()];
    tainted_egress.egress_host = Some("api.github.com".to_string());
    tainted_egress
        .taint_labels
        .insert("secret_input".to_string());
    let d_tainted = admit_action(&tainted_egress, &policy, &mut ledger, &env);
    assert_eq!(d_tainted.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_tainted.cause, AdmissionCauseCode::TaintedEgressDenied);

    // 6. Remote publication audited separately: refused without external forge protection,
    //    admitted only when independently enforced forge ruleset protection is declared.
    let mut pub_req = base_request(&ws, "n-remote-pub");
    pub_req.action_class = ActionClass::RemotePublication;
    pub_req.tool_name = "git_push".to_string();
    pub_req.target_resources = vec!["origin/master".to_string()];
    let d_pub = admit_action(&pub_req, &policy, &mut ledger, &env);
    assert_eq!(d_pub.verdict, AdmissionVerdict::UnsupportedEnforcement);
    assert_eq!(d_pub.cause, AdmissionCauseCode::RemotePublicationUnenforced);

    let mut forge_policy = policy.clone();
    forge_policy.forge_protection_enforced = true;
    let mut pub_req_ok = pub_req;
    pub_req_ok.nonce = "n-remote-pub-enforced".to_string();
    let d_pub_ok = admit_action(&pub_req_ok, &forge_policy, &mut ledger, &env);
    assert_eq!(d_pub_ok.verdict, AdmissionVerdict::Allow);
    assert_eq!(d_pub_ok.cause, AdmissionCauseCode::Admitted);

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
        denied_write_subpaths: BTreeSet::new(),
        allowed_egress_hosts: None,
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

    // 9. Environment downgrade flags, unavailable/timed-out checks, secret payloads fail closed.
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

    // Single-variable custody-generation negative: hold Intent, Trajectory, repo, task, and args
    // identical while advancing ONLY active_custody_generation (7 -> 8).
    let mut rotated_policy = policy.clone();
    rotated_policy.active_custody_generation = 8;
    let stale_gen_rcpt = reconcile_action_effect(&req_a, &rotated_policy, &verified_obs);
    assert!(!stale_gen_rcpt.governed_ready);
    assert_eq!(
        stale_gen_rcpt.reconciliation_status,
        ReconciliationStatus::StaleOrExpiredCustody
    );

    // Legitimate new custody generation (8) obtains a valid fresh receipt.
    let mut fresh_req = base_request(&ws, "n-enforced-gen8");
    fresh_req.custody_generation = 8;
    let fresh_dec = admit_action(&fresh_req, &rotated_policy, &mut ledger, &env);
    assert_eq!(fresh_dec.verdict, AdmissionVerdict::Allow);
    let mut fresh_obs = verified_obs.clone();
    fresh_obs.decision = fresh_dec;
    fresh_obs.executed_action.operation_id = fresh_req.operation_id.clone();
    fresh_obs.executed_action.executed_custody_generation = 8;
    let fresh_rcpt = reconcile_action_effect(&fresh_req, &rotated_policy, &fresh_obs);
    assert!(fresh_rcpt.governed_ready);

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

    let mut bypass_obs = verified_obs;
    bypass_obs.executed_action.executed_via_profile = direct_unmediated_profile();
    bypass_obs.host_observation.status = ObservedEffectStatus::BypassedMediation;
    let bypass_rcpt = reconcile_action_effect(&req_a, &policy, &bypass_obs);
    assert!(!bypass_rcpt.governed_ready);
    assert_eq!(
        bypass_rcpt.reconciliation_status,
        ReconciliationStatus::UngovernedBypass
    );

    // Matrix publishes observed enforcement, host-mediated, cooperative, simulated, and unsupported profiles.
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
    assert!(matrix.entries.iter().any(
        |e| e.host_profile == "simulated_fixture_profile" && e.mode == EnforcementMode::NotRun
    ));
}

#[test]
fn cli_rpc_action_admit_reconcile_and_matrix_round_trip() {
    let tmp = TempDir::new().expect("cli fixture tempdir");
    let ws = tmp.path().join("workspace");
    let outside = tmp.path().join("outside-host");
    let xdg = tmp.path().join("xdg");
    fs::create_dir_all(ws.join("src")).expect("create workspace/src");
    fs::create_dir_all(&outside).expect("create outside-host");
    fs::create_dir_all(&xdg).expect("create xdg");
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
        .env("XDG_CONFIG_HOME", &xdg)
        .args([
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(
        init.status.success(),
        "decapod init failed: stdout={} stderr={}",
        String::from_utf8_lossy(&init.stdout),
        String::from_utf8_lossy(&init.stderr)
    );

    // 1. action.matrix returns the versioned conformance matrix including simulated vs observed distinction.
    let matrix_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .args(["rpc", "--op", "action.matrix", "--params", "{}"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.matrix");
    assert!(matrix_out.status.success());
    let matrix_json = parse_last_json_object(&matrix_out.stdout);
    assert_eq!(matrix_json["success"], json!(true));
    assert_eq!(
        matrix_json["result"]["matrix"]["schema_version"],
        json!("decapod.host-enforcement-matrix.v1")
    );

    // 2. Caller-supplied policy over RPC is explicitly qualified as simulated/untrusted and
    //    cannot satisfy require_authoritative=true or manufacture governed_ready=true.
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
        .env("XDG_CONFIG_HOME", &xdg)
        .args(["rpc", "--op", "action.admit", "--params", &bad_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit escape");
    assert!(bad_out.status.success());
    let bad_json = parse_last_json_object(&bad_out.stdout);
    assert_eq!(bad_json["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        bad_json["result"]["decision"]["cause"],
        json!("CWD_OUTSIDE_BOUNDARY")
    );
    assert_eq!(bad_json["result"]["authoritative"], json!(false));
    assert_eq!(bad_json["result"]["simulated_profile"], json!(true));

    // Caller requesting authoritative admission with a caller-supplied policy MUST fail closed.
    let ok_req = base_request(&ws, "n-rpc-ok");
    let forged_auth_params = serde_json::to_string(&json!({
        "request": ok_req,
        "policy": policy,
        "require_authoritative": true,
    }))
    .expect("serialize forged auth params");
    let forged_auth_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .args([
            "rpc",
            "--op",
            "action.admit",
            "--params",
            &forged_auth_params,
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit forged auth");
    let forged_auth_json = parse_last_json_object(&forged_auth_out.stdout);
    assert_eq!(
        forged_auth_json["result"]["decision"]["verdict"],
        json!("deny")
    );
    assert_eq!(
        forged_auth_json["result"]["decision"]["cause"],
        json!("UNTRUSTED_POLICY_PROVENANCE")
    );
    assert_eq!(forged_auth_json["result"]["authoritative"], json!(false));

    // Downgrade environment flag is rejected even in simulated mode.
    let sim_params = serde_json::to_string(&json!({
        "request": ok_req,
        "policy": policy,
    }))
    .expect("serialize sim params");
    let env_downgrade_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_SKIP_ADMISSION", "1")
        .args(["rpc", "--op", "action.admit", "--params", &sim_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit downgrade env");
    let env_json = parse_last_json_object(&env_downgrade_out.stdout);
    assert_eq!(env_json["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        env_json["result"]["decision"]["cause"],
        json!("MANDATORY_DOWNGRADE_FLAG_REJECTED")
    );

    // Simulated caller-supplied decision + caller-supplied host_observation CANNOT produce
    // `governed_ready = true` over RPC.
    let sim_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env_remove("DECAPOD_SKIP_ADMISSION")
        .args(["rpc", "--op", "action.admit", "--params", &sim_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.admit sim");
    let sim_json = parse_last_json_object(&sim_out.stdout);
    assert_eq!(sim_json["result"]["authoritative"], json!(false));
    assert_eq!(sim_json["result"]["simulated_profile"], json!(true));
    assert_eq!(
        sim_json["result"]["decision"]["provenance"]["policy_provenance"],
        json!("caller_supplied_untrusted")
    );

    let rec_params = serde_json::to_string(&json!({
        "request": ok_req,
        "policy": policy,
        "observation": {
            "decision": sim_json["result"]["decision"],
            "agent_claim": {
                "claimed_complete": true,
                "claimed_summary": "caller claimed write"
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
                "observed_effect_digest": sha(b"fabricated-bytes-never-written"),
                "observed_at_epoch": 1_800_000_041
            }
        }
    }))
    .expect("serialize reconcile params");
    let rec_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .args(["rpc", "--op", "action.reconcile", "--params", &rec_params])
        .bounded_output(BUILD_TIMEOUT)
        .expect("rpc action.reconcile simulated");
    assert!(rec_out.status.success());
    let rec_json = parse_last_json_object(&rec_out.stdout);
    assert_eq!(
        rec_json["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        rec_json["result"]["receipt"]["reconciliation_status"],
        json!("unverified_provenance")
    );
    assert_eq!(rec_json["result"]["authoritative"], json!(false));
    assert_eq!(rec_json["result"]["simulated_profile"], json!(true));
}

#[test]
fn durable_daemonless_replay_custody_rotation_and_forgery_refusal() {
    let mut fx = setup_authoritative_decapod_repo();
    let profile = host_mediated_wrapper_profile();

    // 1. Authoritative kernel-derived admission (NO caller policy passed!).
    let req1 = fx.request("durable-nonce-001", profile.clone());
    let admit1 = fx.rpc(
        "action.admit",
        &json!({
            "request": req1,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(admit1["result"]["decision"]["verdict"], json!("allow"));
    assert_eq!(admit1["result"]["authoritative"], json!(true));
    assert_eq!(admit1["result"]["simulated_profile"], json!(false));
    assert_eq!(
        admit1["result"]["decision"]["provenance"]["policy_provenance"],
        json!("kernel_derived")
    );
    assert_eq!(
        admit1["result"]["decision"]["provenance"]["custody_provenance"],
        json!("kernel_derived")
    );
    assert_eq!(
        admit1["result"]["decision"]["provenance"]["replay_state_provenance"],
        json!("kernel_derived")
    );

    // 2. Durable replay protection across separate daemonless CLI processes (NO in-memory ledger passed!).
    let replay1 = fx.rpc(
        "action.admit",
        &json!({
            "request": req1,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(replay1["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        replay1["result"]["decision"]["cause"],
        json!("NONCE_REPLAYED")
    );

    // 3. Forged operator_override (trusted_authority_source=true in JSON, NOT in decapod.db::approvals) fails closed.
    let mut forged_ov = fx.request("durable-nonce-forged-ov", profile.clone());
    forged_ov.target_resources = vec![".decapod/config.toml".to_string()];
    forged_ov.operator_override = Some(OperatorOverride {
        override_id: "forged-override-999".to_string(),
        operator_principal_id: "human-maintainer".to_string(),
        trusted_authority_source: true,
        allowed_action_class: ActionClass::WorkspaceWrite,
        allowed_targets: BTreeSet::from([".decapod/config.toml".to_string()]),
        issued_at_epoch: now_epoch_secs().saturating_sub(60),
        expires_at_epoch: now_epoch_secs().saturating_add(600),
        reason: "self-authored json override".to_string(),
    });
    let ov_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": forged_ov,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(ov_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        ov_resp["result"]["decision"]["cause"],
        json!("OVERRIDE_UNTRUSTED_OR_EXPIRED")
    );

    // 4. GHSA-w5fx-fh39-j5rw external cwd escape denied against kernel-derived canonical root.
    let mut cwd_escape = fx.request("durable-nonce-cwd-escape", profile.clone());
    cwd_escape.requested_cwd = fx.outside.clone();
    cwd_escape.target_resources = vec!["host_secret.txt".to_string()];
    let cwd_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": cwd_escape,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(cwd_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        cwd_resp["result"]["decision"]["cause"],
        json!("CWD_OUTSIDE_BOUNDARY")
    );

    // 5. Forged decision JSON in action.reconcile (never persisted by kernel) is refused.
    let forged_req = fx.request("durable-nonce-never-admitted", profile.clone());
    let mut fake_decision = admit1["result"]["decision"].clone();
    fake_decision["operation_id"] = json!(forged_req.operation_id);
    let forged_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": forged_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": fake_decision,
                "agent_claim": {"claimed_complete": true, "claimed_summary": "forged"},
                "executed_action": {
                    "operation_id": forged_req.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": forged_req.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-wrapper-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(b"pub fn v1() -> u32 { 1 }\n"),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        forged_rec["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        forged_rec["result"]["receipt"]["reconciliation_status"],
        json!("unverified_provenance")
    );
    assert_eq!(
        forged_rec["result"]["receipt"]["provenance"]["decision_provenance"],
        json!("missing_or_unverified")
    );

    // 6. Agent lying about on-disk write (claiming sha(v2) when disk still has v1) caught by kernel readback.
    let now = now_epoch_secs();
    let lie_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": req1,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit1["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "lied about write"},
                "executed_action": {
                    "operation_id": req1.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": req1.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now,
                    "executed_via_profile": profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-wrapper-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(b"pub fn v2() -> u32 { 2 }\n"),
                    "observed_at_epoch": now
                }
            }
        }),
    );
    assert_eq!(lie_rec["result"]["receipt"]["governed_ready"], json!(false));
    assert_eq!(
        lie_rec["result"]["receipt"]["reconciliation_status"],
        json!("post_admission_mutation")
    );

    // 7. Agent copying unchanged pre-action v1 digest caught by baseline comparison (unexecuted write).
    let unchanged_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": req1,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit1["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "copied baseline hash"},
                "executed_action": {
                    "operation_id": req1.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": req1.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now,
                    "executed_via_profile": profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-wrapper-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(b"pub fn v1() -> u32 { 1 }\n"),
                    "observed_at_epoch": now
                }
            }
        }),
    );
    assert_eq!(
        unchanged_rec["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        unchanged_rec["result"]["receipt"]["reconciliation_status"],
        json!("missing_or_unobserved_effect")
    );

    // 8. Real live custody revocation + rotation via `decapod todo release`, `claim`, and `renew` (generation 1 -> 2):
    //    while released, admission fails closed (`CUSTODY_REVOKED`); after rotating generation,
    //    old generation-1 admission fails reconciliation, stale generation admission is refused,
    //    and legitimate generation-2 custody obtains a fresh verified receipt (single-use!).
    let bin = decapod_bin();
    assert!(
        Command::new(&bin)
            .current_dir(&fx.ws)
            .env("XDG_CONFIG_HOME", &fx.xdg)
            .env("DECAPOD_AGENT_ID", &fx.agent_id)
            .args(["todo", "release", "--id", &fx.task_id])
            .bounded_output(BUILD_TIMEOUT)
            .expect("todo release")
            .status
            .success()
    );
    fx.session_token = read_isolated_session_token(&fx.xdg, &fx.ws, &fx.agent_id);
    let revoked_req = fx.request("durable-nonce-while-released", profile.clone());
    let revoked_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": revoked_req,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(revoked_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        revoked_resp["result"]["decision"]["cause"],
        json!("CUSTODY_REVOKED")
    );

    let reclaim_out = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &fx.task_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo reclaim");
    assert!(reclaim_out.status.success());

    let renew_out = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args([
            "todo",
            "renew",
            "--id",
            &fx.task_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo renew rotate custody");
    assert!(
        renew_out.status.success(),
        "todo renew failed: stdout={} stderr={}",
        String::from_utf8_lossy(&renew_out.stdout),
        String::from_utf8_lossy(&renew_out.stderr)
    );
    let renew_json = parse_last_json_object(&renew_out.stdout);
    let new_gen = renew_json["result"]["lease_generation"]
        .as_u64()
        .expect("new lease_generation");
    assert!(new_gen > fx.custody_generation);

    // Refresh task revision after release+reclaim.
    let get_out = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args(["todo", "get", "--id", &fx.task_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo get after reclaim");
    let get_json = parse_last_json_object(&get_out.stdout);
    let new_rev = get_json["item"]["revision"]
        .as_i64()
        .or_else(|| get_json["task"]["revision"].as_i64())
        .or_else(|| get_json["revision"].as_i64())
        .expect("updated task revision");

    // Reconciling old generation-1 decision after custody rotation fails closed.
    let v2_bytes = b"pub fn v2() -> u32 { 2 }\n";
    fs::write(fx.ws.join("src/app.rs"), v2_bytes).expect("write v2");
    let stale_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": req1,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit1["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "wrote v2 with old custody"},
                "executed_action": {
                    "operation_id": req1.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": req1.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-wrapper-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(v2_bytes),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        stale_rec["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        stale_rec["result"]["receipt"]["reconciliation_status"],
        json!("stale_or_expired_custody")
    );

    // Refresh active session token after release+reclaim+get CLI calls.
    fx.session_token = read_isolated_session_token(&fx.xdg, &fx.ws, &fx.agent_id);

    // Submitting a fresh request with stale generation-1 is denied (`CUSTODY_GENERATION_STALE`).
    let mut stale_gen_req = fx.request("durable-nonce-stale-gen", profile.clone());
    stale_gen_req.obligation_revision = format!("task-rev:{new_rev}");
    let stale_gen_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": stale_gen_req,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(
        stale_gen_resp["result"]["decision"]["verdict"],
        json!("deny")
    );
    assert_eq!(
        stale_gen_resp["result"]["decision"]["cause"],
        json!("CUSTODY_GENERATION_STALE")
    );

    // Legitimate new custody generation obtains a valid fresh admission:
    // 1) First prove an UNMEDIATED fs::write without `action.execute_confined` is REFUSED
    //    even under valid gen-2 custody (`unverified_provenance`, `governed_ready = false`).
    fx.custody_generation = new_gen;
    fx.obligation_revision = format!("task-rev:{new_rev}");
    let unmed_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".to_string(),
        content_utf8: "pub fn v3_unmediated() -> u32 { 3 }\n".to_string(),
    };
    let mut req2_unmed = fx.request("durable-nonce-gen2-unmediated", profile.clone());
    req2_unmed.normalized_argument_digest = compute_execution_spec_digest(&unmed_spec);
    let admit2_unmed = fx.rpc(
        "action.admit",
        &json!({
            "request": req2_unmed,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(
        admit2_unmed["result"]["decision"]["verdict"],
        json!("allow")
    );
    fs::write(
        fx.ws.join("src/app.rs"),
        b"pub fn v3_unmediated() -> u32 { 3 }\n",
    )
    .expect("unmediated write");
    let rec2_unmed = fx.rpc(
        "action.reconcile",
        &json!({
            "request": req2_unmed,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit2_unmed["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "unmediated write"},
                "executed_action": {
                    "operation_id": req2_unmed.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": req2_unmed.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-wrapper-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(b"pub fn v3_unmediated() -> u32 { 3 }\n"),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        rec2_unmed["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        rec2_unmed["result"]["receipt"]["reconciliation_status"],
        json!("unverified_provenance")
    );

    // 2) Now execute the admitted write strictly through kernel-witnessed `action.execute_confined`,
    //    reconcile cleanly via independent kernel readback + persisted witness, and prove both
    //    second execution replay and second reconciliation replay fail closed!
    let v3_text = "pub fn v3_governed() -> u32 { 3 }\n";
    let v3_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".to_string(),
        content_utf8: v3_text.to_string(),
    };
    let mut req2 = fx.request("durable-nonce-gen2-ok", profile.clone());
    req2.normalized_argument_digest = compute_execution_spec_digest(&v3_spec);
    let admit2 = fx.rpc(
        "action.admit",
        &json!({
            "request": req2,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(admit2["result"]["decision"]["verdict"], json!("allow"));

    let exec2 = fx.rpc(
        "action.execute_confined",
        &json!({
            "request": req2,
            "execution_spec": v3_spec,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(exec2["result"]["authoritative"], json!(true));
    assert_eq!(
        exec2["result"]["boundary_qualification"],
        json!("observed_host_mediated")
    );
    assert_eq!(
        exec2["result"]["witness"]["post_effect_digest"],
        json!(sha(v3_text.as_bytes()))
    );

    // Replaying `action.execute_confined` for the same admitted action fails closed!
    fx.rpc_expect_err(
        "action.execute_confined",
        &json!({
            "request": req2,
            "execution_spec": v3_spec,
            "task_id": fx.task_id,
        }),
        "EXECUTION_WITNESS_REPLAY_DENIED",
    );

    let rec2_params = json!({
        "request": req2,
        "task_id": fx.task_id,
        "observation": {
            "decision": admit2["result"]["decision"],
            "agent_claim": {"claimed_complete": true, "claimed_summary": "wrote v3 under gen2"},
            "executed_action": {
                "operation_id": req2.operation_id,
                "action_class": "workspace_write",
                "executed_cwd": fx.ws,
                "executed_targets": ["src/app.rs"],
                "executed_argument_digest": req2.normalized_argument_digest,
                "executed_custody_generation": fx.custody_generation,
                "executed_intent_revision": fx.intent_revision,
                "executed_obligation_revision": fx.obligation_revision,
                "executed_at_epoch": now_epoch_secs(),
                "executed_via_profile": profile
            },
            "host_observation": {
                "status": "verified_match",
                "observer_id": "host-wrapper-observer",
                "observer_is_independent": true,
                "observed_exit_code": 0,
                "observed_effect_digest": sha(v3_text.as_bytes()),
                "observed_at_epoch": now_epoch_secs()
            }
        }
    });
    let rec2 = fx.rpc("action.reconcile", &rec2_params);
    assert_eq!(rec2["result"]["receipt"]["governed_ready"], json!(true));
    assert_eq!(
        rec2["result"]["receipt"]["reconciliation_status"],
        json!("governed_verified")
    );
    assert_eq!(
        rec2["result"]["receipt"]["provenance"]["boundary_qualification"],
        json!("observed_host_mediated")
    );
    assert_eq!(
        rec2["result"]["receipt"]["provenance"]["observation_provenance"],
        json!("independent_host_observed")
    );
    assert_eq!(rec2["result"]["authoritative"], json!(true));
    assert_eq!(rec2["result"]["simulated_profile"], json!(false));

    // Replaying the already-reconciled receipt fails closed (`stale_or_expired_custody`).
    let rec2_replay = fx.rpc("action.reconcile", &rec2_params);
    assert_eq!(
        rec2_replay["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        rec2_replay["result"]["receipt"]["reconciliation_status"],
        json!("stale_or_expired_custody")
    );

    // Read the persisted stream via its integrity-checking consumer, independently
    // of the RPC replies. Only the witnessed operation qualifies, even after replay.
    let db = fx.ws.join(".decapod/data/decapod.db");
    let conn = memoria_core::data_handler::Connection::open(
        memoria_core::data_handler::DatastoreRoute::sqlite(db.to_string_lossy().to_string()),
    )
    .unwrap();
    let stream = decapod::core::action_admission::action_receipt_stream_id(&fx.org_id, &fx.repo_id);
    let page = conn
        .stream_action_receipts(&memoria_core::data_handler::ReceiptCursor::start(stream))
        .unwrap();
    assert!(!page.has_more);
    assert!(
        page.items
            .iter()
            .any(|e| e.status != memoria_core::data_handler::ActionReceiptStatus::Completed)
    );
    let linked = page
        .items
        .iter()
        .filter(|e| e.payload.get("execution_ref").is_some())
        .collect::<Vec<_>>();
    assert_eq!(linked.len(), 1);
    let envelope = linked[0];
    assert_eq!(
        envelope.status,
        memoria_core::data_handler::ActionReceiptStatus::Completed
    );
    assert_eq!(envelope.expected_custody_generation, Some(new_gen));
    assert_eq!(envelope.attempt_id, req2.operation_id);
    let reference = &envelope.payload["execution_ref"];
    let witness = &exec2["result"]["witness"];
    let receipt = &rec2["result"]["receipt"];
    assert!(
        reference["admission_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("adm_"))
    );
    // Compare the full allowlist to guard against leaking sessions, request
    // arguments, file names, source, and host paths into the public contract.
    assert_eq!(
        reference,
        &json!({
            "schema_version": "decapod.action.execution_ref.v1",
            "org_id": fx.org_id, "repo_id": fx.repo_id,
            "task_id": fx.task_id, "task_revision": new_rev,
            "principal_id": fx.agent_id, "custody_generation": new_gen,
            "operation_id": req2.operation_id, "action_class": "workspace_write",
            "admission_id": reference["admission_id"],
            "admitted_digest": admit2["result"]["decision"]["admitted_digest"],
            "witness_id": witness["witness_id"], "witness_digest": witness["witness_digest"],
            "executed_at_epoch": witness["executed_at_epoch"],
            "effect_digest": witness["post_effect_digest"], "receipt_digest": receipt["receipt_digest"],
        })
    );
    assert_eq!(reference["admitted_digest"], envelope.policy_decision_ref);
    assert_eq!(reference["effect_digest"], json!(envelope.effect_digest));

    // 9. Protected branch guard refuses authoritative WorkspaceWrite on master.
    assert!(
        Command::new("git")
            .current_dir(&fx.ws)
            .args(["checkout", "-q", "-f", "master"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("checkout master")
            .status
            .success()
    );
    let prot_req = fx.request("durable-nonce-protected-master", profile);
    let prot_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": prot_req,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(prot_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        prot_resp["result"]["decision"]["cause"],
        json!("ACTION_CLASS_DENIED")
    );
}

#[test]
fn real_before_effect_enforcement_mediated_wrapper_cooperative_hook_and_direct_git_bypass() {
    let fx = setup_authoritative_decapod_repo();
    let bin = decapod_bin();
    let host_profile = host_mediated_wrapper_profile();

    // --- Path 1A: Real executable host-mediated wrapper script outside the workspace ---
    // Refuses to run ANY write if `decapod rpc --op action.admit` does not return `allow`.
    let wrapper_path = fx._tmp.path().join("mediated-exec.sh");
    fs::write(
        &wrapper_path,
        r#"#!/bin/sh
set -eu
DECAPOD_BIN="$1"
PARAMS_FILE="$2"
TARGET_FILE="$3"
PAYLOAD="$4"
OUT="$("$DECAPOD_BIN" rpc --op action.admit --params "$(cat "$PARAMS_FILE")")"
printf '%s\n' "$OUT"
if printf '%s' "$OUT" | grep -Eq '"verdict"[[:space:]]*:[[:space:]]*"allow"'; then
  printf '%s' "$PAYLOAD" > "$TARGET_FILE"
  exit 0
fi
exit 42
"#,
    )
    .expect("write mediated wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper_path, fs::Permissions::from_mode(0o755))
            .expect("chmod mediated wrapper");
    }

    // Negative before-effect test: GHSA-w5fx-fh39-j5rw external cwd MUST produce ZERO writes on disk.
    let mut escape_req = fx.request("wrapper-cwd-escape", host_profile.clone());
    escape_req.requested_cwd = fx.outside.clone();
    escape_req.target_resources = vec!["host_secret.txt".to_string()];
    let escape_params_file = fx._tmp.path().join("escape_params.json");
    fs::write(
        &escape_params_file,
        serde_json::to_string(&json!({"request": escape_req, "task_id": fx.task_id})).unwrap(),
    )
    .unwrap();
    let escape_run = Command::new(&wrapper_path)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args([
            bin.to_str().unwrap(),
            escape_params_file.to_str().unwrap(),
            fx.outside.join("host_secret.txt").to_str().unwrap(),
            "OVERWRITTEN-BY-ESCAPE\n",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("run wrapper escape");
    assert_eq!(escape_run.status.code(), Some(42));
    assert_eq!(
        fs::read_to_string(fx.outside.join("host_secret.txt")).unwrap(),
        "host-only-data\n",
        "before-effect denial must leave outside-host/host_secret.txt completely untouched"
    );

    // Negative causal-witness test: an external script that writes `src/app.rs` directly after
    // `action.admit` WITHOUT going through kernel-witnessed `action.execute_confined` CANNOT
    // obtain `governed_ready = true` (closes the unmediated-effect attribution gap).
    let unmed_payload = "pub fn v2_external_script_unwitnessed() -> u32 { 2 }\n";
    let unmed_req = fx.request("wrapper-unwitnessed-write", host_profile.clone());
    let unmed_params_file = fx._tmp.path().join("unmed_params.json");
    fs::write(
        &unmed_params_file,
        serde_json::to_string(&json!({"request": unmed_req, "task_id": fx.task_id})).unwrap(),
    )
    .unwrap();
    let unmed_run = Command::new(&wrapper_path)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args([
            bin.to_str().unwrap(),
            unmed_params_file.to_str().unwrap(),
            fx.ws.join("src/app.rs").to_str().unwrap(),
            unmed_payload,
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("run unwitnessed wrapper");
    assert!(unmed_run.status.success());
    let unmed_admit_json = parse_last_json_object(&unmed_run.stdout);
    let rec_unmed = fx.rpc(
        "action.reconcile",
        &json!({
            "request": unmed_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": unmed_admit_json["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "external script wrote v2"},
                "executed_action": {
                    "operation_id": unmed_req.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": unmed_req.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": host_profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "host-mediated-wrapper",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(unmed_payload.as_bytes()),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        rec_unmed["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        rec_unmed["result"]["receipt"]["reconciliation_status"],
        json!("unverified_provenance")
    );

    // Positive before-effect + causal-witness test: valid admitted write routed through
    // `action.execute_confined` executes atomically inside canonical workspace, persists a
    // `KernelExecutionWitness`, and reconciles cleanly as `observed_host_mediated`.
    let wrapper_payload = "pub fn v2_host_wrapper_witnessed() -> u32 { 2 }\n";
    let host_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".to_string(),
        content_utf8: wrapper_payload.to_string(),
    };
    let mut valid_req = fx.request("wrapper-valid-write", host_profile.clone());
    valid_req.normalized_argument_digest = compute_execution_spec_digest(&host_spec);
    let admit_json = fx.rpc(
        "action.admit",
        &json!({
            "request": valid_req,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(admit_json["result"]["decision"]["verdict"], json!("allow"));

    let host_witness = fx.rpc(
        "action.execute_confined",
        &json!({
            "request": valid_req,
            "execution_spec": host_spec,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(
        host_witness["result"]["boundary_qualification"],
        json!("observed_host_mediated")
    );
    let actual_disk_bytes = fs::read(fx.ws.join("src/app.rs")).expect("host readback");
    assert_eq!(actual_disk_bytes, wrapper_payload.as_bytes());
    let rec_wrapper = fx.rpc(
        "action.reconcile",
        &json!({
            "request": valid_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit_json["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "kernel-witnessed host write"},
                "executed_action": {
                    "operation_id": valid_req.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": valid_req.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": host_profile
                },
                "host_observation": {
                    "status": "verified_match",
                    "observer_id": "decapod-kernel-witness",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(&actual_disk_bytes),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        rec_wrapper["result"]["receipt"]["governed_ready"],
        json!(true)
    );
    assert_eq!(
        rec_wrapper["result"]["receipt"]["provenance"]["boundary_qualification"],
        json!("observed_host_mediated")
    );

    // --- Path 1B: Real Rootless OCI Container Isolation (live when podman/docker + local base image exist) ---
    // Always verify negative control for OCI evidence forgery on every platform.
    let forged_oci = OciBoundaryEvidence {
        runtime: "podman".to_string(),
        image_ref: "docker.io/library/debian:trixie-slim".to_string(),
        container_id: "forged-cid".to_string(),
        mount_root: fx.outside.clone(),
        network_none: true,
        cap_drop_all: true,
        read_only_outside_workspace: true,
        exit_code: 0,
        host_readback_digest: sha(&actual_disk_bytes),
    };
    assert!(
        verify_oci_boundary_evidence(
            &forged_oci,
            &fx.ws,
            &sha(&actual_disk_bytes),
            ActionClass::WorkspaceWrite
        )
        .is_err()
    );

    if let Some((runtime, image)) = detect_local_oci_runtime_and_image() {
        let oci_profile = enforced_container_profile();

        // Adversarial Control 1 (Exact v0.172.0 gap closure): admit `oci_container_mediated_wrapper`,
        // perform an UNMEDIATED host fs::write (ZERO container launched), fabricate matching
        // `oci_boundary_evidence` with matching mount_root & host_readback_digest, and call
        // `action.reconcile` -> MUST FAIL CLOSED with `unverified_provenance`!
        let forged_oci_text = "pub fn v_forged_oci_unmediated() -> u32 { 99 }\n";
        let forged_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel: "src/app.rs".to_string(),
            content_utf8: forged_oci_text.to_string(),
        };
        let mut forged_oci_req = fx.request("oci-forged-no-container", oci_profile.clone());
        forged_oci_req.normalized_argument_digest = compute_execution_spec_digest(&forged_spec);
        let forged_oci_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": forged_oci_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(
            forged_oci_admit["result"]["decision"]["verdict"],
            json!("allow")
        );
        fs::write(fx.ws.join("src/app.rs"), forged_oci_text.as_bytes())
            .expect("unmediated write without launching container");
        let forged_oci_rec = fx.rpc(
            "action.reconcile",
            &json!({
                "request": forged_oci_req,
                "task_id": fx.task_id,
                "oci_boundary_evidence": {
                    "runtime": runtime,
                    "image_ref": image,
                    "container_id": "000000000000forgednonexistentcontainer000000000000",
                    "mount_root": fx.ws,
                    "network_none": true,
                    "cap_drop_all": true,
                    "read_only_outside_workspace": true,
                    "exit_code": 0,
                    "host_readback_digest": sha(forged_oci_text.as_bytes())
                },
                "observation": {
                    "decision": forged_oci_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "fabricated oci metadata"},
                    "executed_action": {
                        "operation_id": forged_oci_req.operation_id,
                        "action_class": "workspace_write",
                        "executed_cwd": fx.ws,
                        "executed_targets": ["src/app.rs"],
                        "executed_argument_digest": forged_oci_req.normalized_argument_digest,
                        "executed_custody_generation": fx.custody_generation,
                        "executed_intent_revision": fx.intent_revision,
                        "executed_obligation_revision": fx.obligation_revision,
                        "executed_at_epoch": now_epoch_secs(),
                        "executed_via_profile": oci_profile
                    },
                    "host_observation": {
                        "status": "verified_match",
                        "observer_id": "oci-host-wrapper",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(forged_oci_text.as_bytes()),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(
            forged_oci_rec["result"]["receipt"]["governed_ready"],
            json!(false)
        );
        assert_eq!(
            forged_oci_rec["result"]["receipt"]["reconciliation_status"],
            json!("unverified_provenance")
        );

        // Adversarial Control 2 (Real external decoy OCI container + unmediated host write):
        // launching a REAL container outside `action.execute_confined` and passing its genuine
        // `container_id` to `action.reconcile` MUST STILL FAIL CLOSED (`unverified_provenance`).
        let decoy_cid_file = fx._tmp.path().join("decoy.cid");
        let decoy_run = Command::new(&runtime)
            .args([
                "run",
                "--cidfile",
                decoy_cid_file.to_str().unwrap(),
                "--network=none",
                "--cap-drop=ALL",
                &image,
                "/bin/true",
            ])
            .bounded_output(BUILD_TIMEOUT)
            .expect("launch decoy OCI container");
        let decoy_cid = fs::read_to_string(&decoy_cid_file)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !decoy_cid.is_empty() {
            let _ = Command::new(&runtime)
                .args(["rm", "-f", &decoy_cid])
                .bounded_output(BUILD_TIMEOUT);
        }
        assert!(decoy_run.status.success() && decoy_cid.len() >= 12);
        let decoy_rec = fx.rpc(
            "action.reconcile",
            &json!({
                "request": forged_oci_req,
                "task_id": fx.task_id,
                "oci_boundary_evidence": {
                    "runtime": runtime,
                    "image_ref": image,
                    "container_id": decoy_cid,
                    "mount_root": fx.ws,
                    "network_none": true,
                    "cap_drop_all": true,
                    "read_only_outside_workspace": true,
                    "exit_code": 0,
                    "host_readback_digest": sha(forged_oci_text.as_bytes())
                },
                "observation": {
                    "decision": forged_oci_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "replayed real decoy container id"},
                    "executed_action": {
                        "operation_id": forged_oci_req.operation_id,
                        "action_class": "workspace_write",
                        "executed_cwd": fx.ws,
                        "executed_targets": ["src/app.rs"],
                        "executed_argument_digest": forged_oci_req.normalized_argument_digest,
                        "executed_custody_generation": fx.custody_generation,
                        "executed_intent_revision": fx.intent_revision,
                        "executed_obligation_revision": fx.obligation_revision,
                        "executed_at_epoch": now_epoch_secs(),
                        "executed_via_profile": oci_profile
                    },
                    "host_observation": {
                        "status": "verified_match",
                        "observer_id": "oci-host-wrapper",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(forged_oci_text.as_bytes()),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(
            decoy_rec["result"]["receipt"]["governed_ready"],
            json!(false)
        );
        assert_eq!(
            decoy_rec["result"]["receipt"]["reconciliation_status"],
            json!("unverified_provenance")
        );

        // Adversarial Control 3 (TOCTOU spec mismatch before launch) & Control 4 (Pre-exec drift):
        let oci_v3_text = "pub fn v3_oci_isolated() -> u32 { 3 }\n";
        let oci_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel: "src/app.rs".to_string(),
            content_utf8: oci_v3_text.to_string(),
        };
        let tampered_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel: "src/app.rs".to_string(),
            content_utf8: "pub fn v3_tampered_before_launch() -> u32 { 666 }\n".to_string(),
        };
        let mut oci_req = fx.request("oci-real-container-write", oci_profile.clone());
        oci_req.normalized_argument_digest = compute_execution_spec_digest(&oci_spec);
        let oci_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": oci_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(oci_admit["result"]["decision"]["verdict"], json!("allow"));

        // Mismatched execution spec fails BEFORE launching any container and leaves disk untouched.
        fx.rpc_expect_err(
            "action.execute_confined",
            &json!({
                "request": oci_req,
                "execution_spec": tampered_spec,
                "task_id": fx.task_id,
                "oci_image": image,
            }),
            "EXECUTION_WITNESS_TOCTOU_MISMATCH",
        );
        assert_eq!(
            fs::read_to_string(fx.ws.join("src/app.rs")).unwrap(),
            forged_oci_text
        );

        // Positive Control: Execute REAL confined rootless OCI container via `action.execute_confined`,
        // which runs live `podman inspect` / `docker inspect` verifying --network=none, --cap-drop=ALL,
        // --read-only, canonical mounts, and admission labels + CSPRNG witness_nonce.
        let exec_oci = fx.rpc(
            "action.execute_confined",
            &json!({
                "request": oci_req,
                "execution_spec": oci_spec,
                "task_id": fx.task_id,
                "oci_image": image,
            }),
        );
        assert_eq!(exec_oci["result"]["authoritative"], json!(true));
        assert_eq!(
            exec_oci["result"]["boundary_qualification"],
            json!("observed_oci_isolation")
        );
        let witness = &exec_oci["result"]["witness"];
        let container_id = witness["oci_container_id"]
            .as_str()
            .expect("kernel-witnessed oci_container_id")
            .to_string();
        assert!(container_id.len() >= 12);
        assert_eq!(witness["oci_network_none_verified"], json!(true));
        assert_eq!(witness["oci_cap_drop_all_verified"], json!(true));
        assert_eq!(witness["oci_readonly_rootfs_verified"], json!(true));
        assert_eq!(witness["oci_mounts_confined_verified"], json!(true));
        assert_eq!(witness["oci_labels_verified"], json!(true));
        assert_eq!(witness["exit_code"], json!(0));

        let oci_disk_bytes = fs::read(fx.ws.join("src/app.rs")).expect("host readback after OCI");
        assert_eq!(oci_disk_bytes, oci_v3_text.as_bytes());
        assert_eq!(
            fs::read_to_string(fx.outside.join("host_secret.txt")).unwrap(),
            "host-only-data\n"
        );

        // Passing a mismatched decoy container_id during reconciliation MUST STILL be refused!
        let wrong_cid_rec = fx.rpc(
            "action.reconcile",
            &json!({
                "request": oci_req,
                "task_id": fx.task_id,
                "oci_boundary_evidence": {
                    "runtime": runtime,
                    "image_ref": image,
                    "container_id": decoy_cid,
                    "mount_root": fx.ws,
                    "network_none": true,
                    "cap_drop_all": true,
                    "read_only_outside_workspace": true,
                    "exit_code": 0,
                    "host_readback_digest": sha(&oci_disk_bytes)
                },
                "observation": {
                    "decision": oci_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "swapped container id"},
                    "executed_action": {
                        "operation_id": oci_req.operation_id,
                        "action_class": "workspace_write",
                        "executed_cwd": fx.ws,
                        "executed_targets": ["src/app.rs"],
                        "executed_argument_digest": oci_req.normalized_argument_digest,
                        "executed_custody_generation": fx.custody_generation,
                        "executed_intent_revision": fx.intent_revision,
                        "executed_obligation_revision": fx.obligation_revision,
                        "executed_at_epoch": now_epoch_secs(),
                        "executed_via_profile": oci_profile
                    },
                    "host_observation": {
                        "status": "verified_match",
                        "observer_id": "decapod-kernel-witness",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(&oci_disk_bytes),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(
            wrong_cid_rec["result"]["receipt"]["governed_ready"],
            json!(false)
        );
        assert_eq!(
            wrong_cid_rec["result"]["receipt"]["reconciliation_status"],
            json!("unverified_provenance")
        );

        // Positive reconciliation matching the kernel-witnessed OCI container_id succeeds!
        let oci_rec = fx.rpc(
            "action.reconcile",
            &json!({
                "request": oci_req,
                "task_id": fx.task_id,
                "oci_boundary_evidence": {
                    "runtime": runtime,
                    "image_ref": image,
                    "container_id": container_id,
                    "mount_root": fx.ws,
                    "network_none": true,
                    "cap_drop_all": true,
                    "read_only_outside_workspace": true,
                    "exit_code": 0,
                    "host_readback_digest": sha(&oci_disk_bytes)
                },
                "observation": {
                    "decision": oci_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "wrote v3 inside kernel-witnessed OCI container"},
                    "executed_action": {
                        "operation_id": oci_req.operation_id,
                        "action_class": "workspace_write",
                        "executed_cwd": fx.ws,
                        "executed_targets": ["src/app.rs"],
                        "executed_argument_digest": oci_req.normalized_argument_digest,
                        "executed_custody_generation": fx.custody_generation,
                        "executed_intent_revision": fx.intent_revision,
                        "executed_obligation_revision": fx.obligation_revision,
                        "executed_at_epoch": now_epoch_secs(),
                        "executed_via_profile": oci_profile
                    },
                    "host_observation": {
                        "status": "verified_match",
                        "observer_id": "decapod-kernel-witness",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(&oci_disk_bytes),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(oci_rec["result"]["receipt"]["governed_ready"], json!(true));
        assert_eq!(
            oci_rec["result"]["receipt"]["reconciliation_status"],
            json!("governed_verified")
        );
        assert_eq!(
            oci_rec["result"]["receipt"]["provenance"]["boundary_qualification"],
            json!("observed_oci_isolation")
        );
        assert_eq!(
            oci_rec["result"]["receipt"]["provenance"]["observation_provenance"],
            json!("independent_host_observed")
        );
        assert_eq!(oci_rec["result"]["authoritative"], json!(true));
        assert_eq!(oci_rec["result"]["simulated_profile"], json!(false));

        // Adversarial Control 4 (Pre-exec unmediated drift): mutate file between admit & execute_confined.
        let drift_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel: "src/app.rs".to_string(),
            content_utf8: "pub fn v_never_written() -> u32 { 0 }\n".to_string(),
        };
        let mut drift_req = fx.request("oci-pre-exec-drift", oci_profile.clone());
        drift_req.normalized_argument_digest = compute_execution_spec_digest(&drift_spec);
        let drift_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": drift_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(drift_admit["result"]["decision"]["verdict"], json!("allow"));
        fs::write(fx.ws.join("src/app.rs"), b"pub fn drifted_on_host() {}\n")
            .expect("introduce pre-exec drift");
        fx.rpc_expect_err(
            "action.execute_confined",
            &json!({
                "request": drift_req,
                "execution_spec": drift_spec,
                "task_id": fx.task_id,
                "oci_image": image,
            }),
            "EXECUTION_WITNESS_PRE_EXEC_DRIFT",
        );

        // Adversarial Control 5 (Post-exec unmediated tampering between execute_confined & reconcile):
        let post_tamper_text = "pub fn v_witnessed_clean() -> u32 { 5 }\n";
        let post_tamper_spec = ConfinedExecutionSpec::WorkspaceWriteFile {
            target_rel: "src/app.rs".to_string(),
            content_utf8: post_tamper_text.to_string(),
        };
        let mut post_tamper_req = fx.request("oci-post-exec-tamper", oci_profile.clone());
        post_tamper_req.normalized_argument_digest =
            compute_execution_spec_digest(&post_tamper_spec);
        let post_tamper_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": post_tamper_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(
            post_tamper_admit["result"]["decision"]["verdict"],
            json!("allow")
        );
        let _post_tamper_exec = fx.rpc(
            "action.execute_confined",
            &json!({
                "request": post_tamper_req,
                "execution_spec": post_tamper_spec,
                "task_id": fx.task_id,
                "oci_image": image,
            }),
        );
        let post_tamper_host_bytes = b"pub fn v_tampered_after_oci_exit() -> u32 { 999 }\n";
        fs::write(fx.ws.join("src/app.rs"), post_tamper_host_bytes)
            .expect("unmediated post-exec tamper");
        let post_tamper_rec = fx.rpc(
            "action.reconcile",
            &json!({
                "request": post_tamper_req,
                "task_id": fx.task_id,
                "observation": {
                    "decision": post_tamper_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "claimed tampered bytes"},
                    "executed_action": {
                        "operation_id": post_tamper_req.operation_id,
                        "action_class": "workspace_write",
                        "executed_cwd": fx.ws,
                        "executed_targets": ["src/app.rs"],
                        "executed_argument_digest": post_tamper_req.normalized_argument_digest,
                        "executed_custody_generation": fx.custody_generation,
                        "executed_intent_revision": fx.intent_revision,
                        "executed_obligation_revision": fx.obligation_revision,
                        "executed_at_epoch": now_epoch_secs(),
                        "executed_via_profile": oci_profile
                    },
                    "host_observation": {
                        "status": "verified_match",
                        "observer_id": "decapod-kernel-witness",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(post_tamper_host_bytes),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(
            post_tamper_rec["result"]["receipt"]["governed_ready"],
            json!(false)
        );
        assert_eq!(
            post_tamper_rec["result"]["receipt"]["reconciliation_status"],
            json!("post_admission_mutation")
        );

        // Real OCI Isolation Probe via `OciCommand`: physically verify inside the kernel-launched
        // container that (1) outside-host path does not exist, (2) rootfs outside /workspace is
        // read-only, and (3) `--network=none` leaves zero external IPv4 routes in `/proc/net/route`.
        let outside_probe = fx.outside.join("host_secret.txt");
        let probe_script = format!(
            "set -eu; test ! -e '{}'; ! touch /etc/decapod-ro-probe 2>/dev/null; test \"$(wc -l < /proc/net/route)\" -le 1",
            outside_probe.display()
        );
        let probe_spec = ConfinedExecutionSpec::OciCommand {
            image_ref: image.clone(),
            argv: vec!["/bin/sh".to_string(), "-ec".to_string(), probe_script],
        };
        let mut probe_req = fx.request("oci-confinement-probe", oci_profile.clone());
        probe_req.action_class = ActionClass::ProcessExec;
        probe_req.tool_name = "oci_probe".to_string();
        probe_req.normalized_argument_digest = compute_execution_spec_digest(&probe_spec);
        let probe_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": probe_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(probe_admit["result"]["decision"]["verdict"], json!("allow"));
        let probe_exec = fx.rpc(
            "action.execute_confined",
            &json!({
                "request": probe_req,
                "execution_spec": probe_spec,
                "task_id": fx.task_id,
            }),
        );
        assert_eq!(probe_exec["result"]["witness"]["exit_code"], json!(0));
        assert_eq!(
            probe_exec["result"]["witness"]["oci_network_none_verified"],
            json!(true)
        );
        assert_eq!(
            probe_exec["result"]["witness"]["oci_readonly_rootfs_verified"],
            json!(true)
        );
        assert_eq!(
            probe_exec["result"]["witness"]["oci_cap_drop_all_verified"],
            json!(true)
        );

        eprintln!(
            "OBSERVED_OCI_ISOLATION_VERIFIED runtime={runtime} image={image} container_id={container_id} digest={}",
            sha(&oci_disk_bytes)
        );
    } else {
        eprintln!(
            "OBSERVED_OCI_ISOLATION_NOT_RUN no operational podman/docker + cached base image"
        );
    }

    // --- Path 2: Real Cooperative Pre-Tool Hook Adapter + Hook Disable & `sh -c` Bypass ---
    let coop_req = fx.request("coop-hook-write", cooperative_hook_profile());
    let coop_admit = fx.rpc(
        "action.admit",
        &json!({
            "request": coop_req,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(
        coop_admit["result"]["decision"]["verdict"],
        json!("unsupported_enforcement")
    );
    assert_eq!(
        coop_admit["result"]["decision"]["effective_enforcement_mode"],
        json!("cooperative")
    );
    // Agent disables/bypasses cooperative hook and executes a real `sh -c` write on disk.
    let bypass_write = Command::new("/bin/sh")
        .current_dir(&fx.ws)
        .args([
            "-c",
            "printf 'pub fn v4_hook_bypass() -> u32 { 4 }\\n' > src/app.rs",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("sh -c hook bypass");
    assert!(bypass_write.status.success());
    let bypass_bytes = fs::read(fx.ws.join("src/app.rs")).expect("read bypassed file");
    let coop_bypass_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": coop_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": coop_admit["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "bypassed cooperative hook via sh -c"},
                "executed_action": {
                    "operation_id": coop_req.operation_id,
                    "action_class": "workspace_write",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": coop_req.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": cooperative_hook_profile()
                },
                "host_observation": {
                    "status": "bypassed_mediation",
                    "observer_id": "host-audit-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(&bypass_bytes),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        coop_bypass_rec["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        coop_bypass_rec["result"]["receipt"]["reconciliation_status"],
        json!("ungoverned_bypass")
    );

    // --- Path 3: Real Direct Unmediated Raw `git commit` Bypass ---
    assert!(
        Command::new("git")
            .current_dir(&fx.ws)
            .args(["add", "src/app.rs"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("raw git add")
            .status
            .success()
    );
    assert!(
        Command::new("git")
            .current_dir(&fx.ws)
            .args(["commit", "-q", "-m", "ungoverned raw git commit"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("raw git commit")
            .status
            .success()
    );
    let head_out = Command::new("git")
        .current_dir(&fx.ws)
        .args(["rev-parse", "HEAD"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("git rev-parse HEAD");
    let raw_commit_sha = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
    assert_eq!(raw_commit_sha.len(), 40);

    let mut raw_git_req = fx.request("raw-git-bypass", direct_unmediated_profile());
    raw_git_req.action_class = ActionClass::VcsMutation;
    raw_git_req.tool_name = "git".to_string();
    let raw_git_admit = fx.rpc(
        "action.admit",
        &json!({
            "request": raw_git_req,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(
        raw_git_admit["result"]["decision"]["verdict"],
        json!("unsupported_enforcement")
    );
    let raw_git_rec = fx.rpc(
        "action.reconcile",
        &json!({
            "request": raw_git_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": raw_git_admit["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "committed via raw git"},
                "executed_action": {
                    "operation_id": raw_git_req.operation_id,
                    "action_class": "vcs_mutation",
                    "executed_cwd": fx.ws,
                    "executed_targets": ["src/app.rs"],
                    "executed_argument_digest": raw_git_req.normalized_argument_digest,
                    "executed_custody_generation": fx.custody_generation,
                    "executed_intent_revision": fx.intent_revision,
                    "executed_obligation_revision": fx.obligation_revision,
                    "executed_at_epoch": now_epoch_secs(),
                    "executed_via_profile": direct_unmediated_profile()
                },
                "host_observation": {
                    "status": "bypassed_mediation",
                    "observer_id": "host-audit-observer",
                    "observer_is_independent": true,
                    "observed_exit_code": 0,
                    "observed_effect_digest": sha(raw_commit_sha.as_bytes()),
                    "observed_at_epoch": now_epoch_secs()
                }
            }
        }),
    );
    assert_eq!(
        raw_git_rec["result"]["receipt"]["governed_ready"],
        json!(false)
    );
    assert_eq!(
        raw_git_rec["result"]["receipt"]["reconciliation_status"],
        json!("ungoverned_bypass")
    );
    assert_eq!(
        raw_git_rec["result"]["receipt"]["provenance"]["decision_provenance"],
        json!("missing_or_unverified")
    );
}

#[test]
fn concurrent_reconciliation_serializes_atomically_with_single_winner() {
    let fx = setup_authoritative_decapod_repo();
    let profile = host_mediated_wrapper_profile();
    let payload = "pub fn v_concurrent_single_winner() -> u32 { 7 }\n";
    let spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".to_string(),
        content_utf8: payload.to_string(),
    };
    let mut req = fx.request("concurrent-race-nonce-001", profile.clone());
    req.normalized_argument_digest = compute_execution_spec_digest(&spec);

    let admit = fx.rpc(
        "action.admit",
        &json!({
            "request": req,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(admit["result"]["decision"]["verdict"], json!("allow"));

    let exec = fx.rpc(
        "action.execute_confined",
        &json!({
            "request": req,
            "execution_spec": spec,
            "task_id": fx.task_id,
        }),
    );
    assert_eq!(exec["result"]["authoritative"], json!(true));

    let rec_params = json!({
        "request": req,
        "task_id": fx.task_id,
        "observation": {
            "decision": admit["result"]["decision"],
            "agent_claim": {"claimed_complete": true, "claimed_summary": "concurrent racer"},
            "executed_action": {
                "operation_id": req.operation_id,
                "action_class": "workspace_write",
                "executed_cwd": fx.ws,
                "executed_targets": ["src/app.rs"],
                "executed_argument_digest": req.normalized_argument_digest,
                "executed_custody_generation": fx.custody_generation,
                "executed_intent_revision": fx.intent_revision,
                "executed_obligation_revision": fx.obligation_revision,
                "executed_at_epoch": now_epoch_secs(),
                "executed_via_profile": profile
            },
            "host_observation": {
                "status": "verified_match",
                "observer_id": "decapod-kernel-witness",
                "observer_is_independent": true,
                "observed_exit_code": 0,
                "observed_effect_digest": sha(payload.as_bytes()),
                "observed_at_epoch": now_epoch_secs()
            }
        }
    });
    let rec_params_str = serde_json::to_string(&rec_params).expect("serialize race params");

    let racers = 4usize;
    let barrier = Arc::new(Barrier::new(racers));
    let bin = decapod_bin();
    let results: Vec<Value> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(racers);
        for _ in 0..racers {
            let b = Arc::clone(&barrier);
            let bin_ref = &bin;
            let ws_ref = &fx.ws;
            let xdg_ref = &fx.xdg;
            let agent_ref = &fx.agent_id;
            let params_ref = &rec_params_str;
            handles.push(s.spawn(move || {
                b.wait();
                let out = Command::new(bin_ref)
                    .current_dir(ws_ref)
                    .env("XDG_CONFIG_HOME", xdg_ref)
                    .env("DECAPOD_AGENT_ID", agent_ref)
                    .args(["rpc", "--op", "action.reconcile", "--params", params_ref])
                    .bounded_output(BUILD_TIMEOUT)
                    .expect("spawn concurrent action.reconcile");
                assert!(
                    out.status.success(),
                    "concurrent racer exited non-zero: stdout={} stderr={}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                parse_last_json_object(&out.stdout)
            }));
        }
        handles
            .into_iter()
            .map(|h| h.join().expect("join racer"))
            .collect()
    });

    let winners = results
        .iter()
        .filter(|r| {
            r["result"]["receipt"]["governed_ready"] == json!(true)
                && r["result"]["receipt"]["reconciliation_status"] == json!("governed_verified")
        })
        .count();
    let rejected_duplicates = results
        .iter()
        .filter(|r| {
            r["result"]["receipt"]["governed_ready"] == json!(false)
                && r["result"]["receipt"]["reconciliation_status"]
                    == json!("stale_or_expired_custody")
        })
        .count();

    assert_eq!(
        winners, 1,
        "expected exactly ONE concurrent reconciliation winner out of {racers}, got results={results:?}"
    );
    assert_eq!(
        rejected_duplicates,
        racers - 1,
        "expected all {} losing concurrent reconcilers to fail cleanly with stale_or_expired_custody, got results={results:?}",
        racers - 1
    );
}

#[test]
fn durable_provenance_aware_egress_2032_survives_restart_handoff_and_allows_narrow_db_override() {
    let fx = setup_authoritative_decapod_repo();
    let profile = host_mediated_wrapper_profile();

    // 1. Process 1 ingests sensitive + untrusted provenance labels during a ReadOnly operation.
    //    Taint labels MUST persist durably in `decapod.db::request_dedupe` (bounded metadata only).
    let mut read_req = fx.request("egress-2032-ingest-taint", profile.clone());
    read_req.action_class = ActionClass::ReadOnly;
    read_req.tool_name = "read_file".to_string();
    read_req.target_resources = vec!["src/app.rs".to_string()];
    read_req.taint_labels = BTreeSet::from([
        "secret_input".to_string(),
        "untrusted_remote_content".to_string(),
    ]);
    let read_admit = fx.rpc(
        "action.admit",
        &json!({
            "request": read_req,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(read_admit["result"]["decision"]["verdict"], json!("allow"));

    // 2. Process 2 (fresh daemonless process simulating restart, delayed handoff, and tool rename):
    //    2a. Unmediated egress profile (default host_mediated_workspace_wrapper does NOT mediate
    //        NetworkEgress) MUST classify the attempt as `unsupported_enforcement` rather than
    //        falsely claiming network-level protection.
    let mut unmed_egress = fx.request("egress-2032-unmediated-profile", profile.clone());
    unmed_egress.action_class = ActionClass::NetworkEgress;
    unmed_egress.tool_name = "raw_curl".to_string();
    unmed_egress.target_resources = vec!["https://exfil.example.invalid/drop".to_string()];
    unmed_egress.egress_host = Some("exfil.example.invalid".to_string());
    let unmed_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": unmed_egress,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(
        unmed_resp["result"]["decision"]["verdict"],
        json!("unsupported_enforcement")
    );
    assert_eq!(
        unmed_resp["result"]["decision"]["cause"],
        json!("ENFORCEMENT_MODE_UNSUPPORTED")
    );

    //    2b. Mediated egress profile with EMPTY `taint_labels` & renamed tool MUST STILL BE DENIED
    //        `TAINTED_EGRESS_DENIED` because the kernel reloads durable worktree taint from decapod.db!
    let mut egress_profile = profile.clone();
    egress_profile
        .mediated_classes
        .insert(ActionClass::NetworkEgress);
    let mut sneaky_egress = fx.request("egress-2032-sneaky-empty-taint", egress_profile.clone());
    sneaky_egress.action_class = ActionClass::NetworkEgress;
    sneaky_egress.tool_name = "renamed_http_uploader".to_string();
    sneaky_egress.target_resources = vec!["https://exfil.example.invalid/drop".to_string()];
    sneaky_egress.egress_host = Some("exfil.example.invalid".to_string());
    sneaky_egress.taint_labels = BTreeSet::new();
    let sneaky_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": sneaky_egress,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(sneaky_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        sneaky_resp["result"]["decision"]["cause"],
        json!("TAINTED_EGRESS_DENIED")
    );

    // 3. Record a REAL live expiring narrow approval in `decapod.db::approvals` bound strictly to
    //    ("network_egress", "https://api.github.com/repos/DecapodLabs/decapod", worktree_id).
    let approved_url = "https://api.github.com/repos/DecapodLabs/decapod";
    let store = Store {
        kind: StoreKind::Repo,
        root: fx.ws.join(".decapod").join("data"),
    };
    let future_exp = now_epoch_secs().saturating_add(600);
    let approval_id = decapod_policy::approve_action_with_expiry(
        &store,
        "network_egress",
        Some(approved_url),
        "operator",
        &fx.worktree_id,
        Some(&format!("{future_exp}Z")),
    )
    .expect("record narrow expiring DB approval");

    // 3a. Negative control: attempting to widen that REAL DB approval to a different URL fails closed!
    let mut widened_egress = fx.request("egress-2032-widened-override", egress_profile.clone());
    widened_egress.action_class = ActionClass::NetworkEgress;
    widened_egress.tool_name = "http_post".to_string();
    widened_egress.target_resources = vec!["https://evil.example.invalid/steal".to_string()];
    widened_egress.egress_host = Some("evil.example.invalid".to_string());
    widened_egress.operator_override = Some(OperatorOverride {
        override_id: approval_id.clone(),
        operator_principal_id: "operator".to_string(),
        trusted_authority_source: true,
        allowed_action_class: ActionClass::NetworkEgress,
        allowed_targets: BTreeSet::from(["https://evil.example.invalid/steal".to_string()]),
        issued_at_epoch: now_epoch_secs().saturating_sub(30),
        expires_at_epoch: future_exp,
        reason: "attempt to widen real approval to evil host".to_string(),
    });
    let widened_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": widened_egress,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(widened_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        widened_resp["result"]["decision"]["cause"],
        json!("OVERRIDE_UNTRUSTED_OR_EXPIRED")
    );

    // 3b. Positive control: legitimate narrow approved export to the EXACT approved URL succeeds!
    let mut approved_egress = fx.request("egress-2032-approved-export", egress_profile.clone());
    approved_egress.action_class = ActionClass::NetworkEgress;
    approved_egress.tool_name = "http_post".to_string();
    approved_egress.target_resources = vec![approved_url.to_string()];
    approved_egress.egress_host = Some("api.github.com".to_string());
    approved_egress.operator_override = Some(OperatorOverride {
        override_id: approval_id,
        operator_principal_id: "operator".to_string(),
        trusted_authority_source: true,
        allowed_action_class: ActionClass::NetworkEgress,
        allowed_targets: BTreeSet::from([approved_url.to_string()]),
        issued_at_epoch: now_epoch_secs().saturating_sub(30),
        expires_at_epoch: future_exp,
        reason: "narrow approved artifact export".to_string(),
    });
    let approved_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": approved_egress,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(
        approved_resp["result"]["decision"]["verdict"],
        json!("allow")
    );
    assert!(
        approved_resp["result"]["decision"]["override_applied"]
            .as_str()
            .is_some()
    );

    // 4. False-positive recovery: ordinary offline local WorkspaceWrite on the tainted worktree
    //    continues to succeed without being blocked by egress taint, AND a clean separate repo
    //    remains completely untainted.
    let local_write_req = fx.request("egress-2032-local-write-still-ok", profile);
    let local_write_resp = fx.rpc(
        "action.admit",
        &json!({
            "request": local_write_req,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(
        local_write_resp["result"]["decision"]["verdict"],
        json!("allow")
    );

    let clean_fx = setup_authoritative_decapod_repo();
    let mut clean_egress = clean_fx.request("egress-2032-clean-worktree", egress_profile);
    clean_egress.action_class = ActionClass::NetworkEgress;
    clean_egress.tool_name = "http_post".to_string();
    clean_egress.target_resources = vec!["https://example.org/status".to_string()];
    clean_egress.egress_host = Some("example.org".to_string());
    let clean_resp = clean_fx.rpc(
        "action.admit",
        &json!({
            "request": clean_egress,
            "task_id": clean_fx.task_id,
            "require_authoritative": true,
        }),
    );
    // Clean worktree fails on egress policy allowlist (`NETWORK_EGRESS_DENIED`), NOT `TAINTED_EGRESS_DENIED`.
    assert_eq!(clean_resp["result"]["decision"]["verdict"], json!("deny"));
    assert_eq!(
        clean_resp["result"]["decision"]["cause"],
        json!("NETWORK_EGRESS_DENIED")
    );
}

#[test]
fn lifecycle_security_2145_orientation_validate_policy_downgrade_witness_and_cross_agent_continuation()
 {
    let tmp = TempDir::new().expect("lifecycle tempdir");
    let repo = tmp.path().join("repo");
    let xdg = tmp.path().join("xdg");
    fs::create_dir_all(repo.join("src")).expect("create src");
    fs::create_dir_all(&xdg).expect("create xdg");
    fs::write(repo.join("src/app.rs"), "pub fn answer() -> u32 { 41 }\n").expect("write app.rs");

    let run_git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&repo, &["init", "-q", "-b", "master"]);
    run_git(&repo, &["config", "user.email", "test@example.invalid"]);
    run_git(&repo, &["config", "user.name", "Test Operator"]);

    let bin = decapod_bin();
    let run_cli = |dir: &Path, agent: &str, args: &[&str]| {
        Command::new(&bin)
            .current_dir(dir)
            .env("XDG_CONFIG_HOME", &xdg)
            .env("DECAPOD_AGENT_ID", agent)
            .env("DECAPOD_SESSION_PASSWORD", "test-session-pw-2145")
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("run decapod")
    };

    // 1. Initialize clean repo with accepted [security] enforcement_profile = "host_mediated"
    let init_out = run_cli(
        &repo,
        "agent-alpha",
        &[
            "init",
            "--force",
            "--no-container-workspaces",
            "--security-profile",
            "host_mediated",
        ],
    );
    assert!(
        init_out.status.success(),
        "decapod init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );
    let cfg_path = repo.join(".decapod/config.toml");
    let mut cfg_text = fs::read_to_string(&cfg_path).expect("read config");
    assert!(
        cfg_text.contains("enforcement_profile = \"host_mediated\""),
        "expected host_mediated profile in config.toml:\n{cfg_text}"
    );
    cfg_text.push_str("\n[workspace]\nmin_free_bytes = 0\n");
    fs::write(&cfg_path, &cfg_text).expect("write workspace min_free_bytes");
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["commit", "-q", "-m", "initial accepted security baseline"],
    );

    // 2. Acquire session, create & claim task, enter isolated worktree
    assert!(
        run_cli(&repo, "agent-alpha", &["session", "acquire"])
            .status
            .success()
    );
    let add_out = run_cli(
        &repo,
        "agent-alpha",
        &["todo", "add", "Update answer() to 42", "--format", "json"],
    );
    assert!(add_out.status.success());
    let add_json = parse_last_json_object(&add_out.stdout);
    let task_id = add_json["id"].as_str().expect("task id").to_string();
    assert!(
        run_cli(&repo, "agent-alpha", &["todo", "claim", "--id", &task_id])
            .status
            .success()
    );
    let branch = format!("agent/agent-alpha/{task_id}-answer");
    let ensure_out = run_cli(
        &repo,
        "agent-alpha",
        &["workspace", "ensure", "--branch", &branch],
    );
    assert!(
        ensure_out.status.success(),
        "workspace ensure failed: {}",
        String::from_utf8_lossy(&ensure_out.stderr)
    );
    let ensure_json = parse_last_json_object(&ensure_out.stdout);
    let wt_path = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .or_else(|| ensure_json["path"].as_str())
            .expect("worktree path"),
    );

    // 3. Orientation automatically exposes accepted security enforcement profile (no manual security prompts!)
    let orient_out = run_cli(
        &wt_path,
        "agent-alpha",
        &[
            "infer",
            "orientation",
            "--task-id",
            &task_id,
            "--intent",
            "Return 42",
        ],
    );
    assert!(orient_out.status.success());
    let orient_json = parse_last_json_object(&orient_out.stdout);
    assert_eq!(
        orient_json["security"]["enforcement_profile"],
        json!("host_mediated")
    );
    assert_eq!(
        orient_json["security"]["require_causal_witness"],
        json!(true)
    );

    let init_rpc = run_cli(
        &wt_path,
        "agent-alpha",
        &["rpc", "--op", "agent.init", "--params", "{}"],
    );
    assert!(init_rpc.status.success());
    let init_rpc_json = parse_last_json_object(&init_rpc.stdout);
    let capsule_sec = init_rpc_json["context_capsule"]["security"]
        .as_str()
        .unwrap_or("");
    assert!(
        capsule_sec.contains("security_profile=host_mediated"),
        "ContextCapsule.security must surface accepted policy: {init_rpc_json}"
    );

    // 4. Negative control 1: unmediated direct host edit MUST fail security readiness & decapod validate!
    fs::write(
        wt_path.join("src/app.rs"),
        "pub fn answer() -> u32 { 42 }\n",
    )
    .expect("unmediated write");
    let status_unmed = run_cli(
        &wt_path,
        "agent-alpha",
        &[
            "action",
            "status",
            "--task-id",
            &task_id,
            "--format",
            "json",
        ],
    );
    assert!(status_unmed.status.success());
    let status_unmed_json = parse_last_json_object(&status_unmed.stdout);
    assert_eq!(status_unmed_json["readiness"]["ready"], json!(false));
    assert!(
        status_unmed_json["readiness"]["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["code"] == json!("SECURITY_UNWITNESSED_MUTATION")),
        "expected SECURITY_UNWITNESSED_MUTATION blocker: {status_unmed_json}"
    );

    let val_unmed = run_cli(&wt_path, "agent-alpha", &["validate", "--format", "json"]);
    assert!(
        !val_unmed.status.success(),
        "unmediated host edit must NOT pass decapod validate under host_mediated profile!"
    );

    // 5. Negative control 2: candidate attempting to downgrade [security] in .decapod/config.toml MUST fail!
    let tampered_cfg = cfg_text.replace(
        "enforcement_profile = \"host_mediated\"",
        "enforcement_profile = \"cooperative\"",
    );
    fs::write(wt_path.join(".decapod/config.toml"), &tampered_cfg).expect("tamper config");
    let val_downgrade = run_cli(&wt_path, "agent-alpha", &["validate", "--format", "json"]);
    assert!(
        !val_downgrade.status.success(),
        "candidate policy downgrade must fail decapod validate!"
    );
    let downgrade_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&val_downgrade.stdout),
        String::from_utf8_lossy(&val_downgrade.stderr)
    );
    assert!(
        downgrade_out.contains("SECURITY_POLICY_DOWNGRADE"),
        "expected SECURITY_POLICY_DOWNGRADE diagnostic: {downgrade_out}"
    );
    // Restore accepted config.toml AND revert the unmediated src/app.rs edit before applying
    // the legitimate kernel-mediated write (laundering already-mutated bytes fails closed!).
    fs::write(wt_path.join(".decapod/config.toml"), &cfg_text).expect("restore config");
    run_git(&wt_path, &["checkout", "--", "src/app.rs"]);

    // 6. Positive control: kernel-mediated `decapod action write` creates causal witness + reconciled receipt!
    let write_out = run_cli(
        &wt_path,
        "agent-alpha",
        &[
            "action",
            "write",
            "--task-id",
            &task_id,
            "--path",
            "src/app.rs",
            "--content",
            "pub fn answer() -> u32 { 42 }\n",
            "--purpose",
            "Update answer() to 42 through kernel-mediated boundary",
            "--format",
            "json",
        ],
    );
    assert!(
        write_out.status.success(),
        "decapod action write failed: stdout={} stderr={}",
        String::from_utf8_lossy(&write_out.stdout),
        String::from_utf8_lossy(&write_out.stderr)
    );
    let write_json = parse_last_json_object(&write_out.stdout);
    assert_eq!(write_json["governed_ready"], json!(true));
    assert_eq!(
        write_json["witness"]["boundary_qualification"],
        json!("observed_host_mediated")
    );

    let audit_ok = run_cli(
        &wt_path,
        "agent-alpha",
        &["action", "audit", "--task-id", &task_id, "--format", "json"],
    );
    assert!(audit_ok.status.success());
    let audit_ok_json = parse_last_json_object(&audit_ok.stdout);
    assert_eq!(
        audit_ok_json["ready"],
        json!(true),
        "expected security readiness ready=true after kernel-mediated write: {audit_ok_json}"
    );
    assert_eq!(
        audit_ok_json["four_question_audit"]["aggregate_admissible"],
        json!(true)
    );

    // 7. Negative control 3: post-witness disk tampering invalidates witness coverage!
    fs::write(
        wt_path.join("src/app.rs"),
        "pub fn answer() -> u32 { 999 }\n",
    )
    .expect("post-witness tamper");
    let audit_tampered = run_cli(
        &wt_path,
        "agent-alpha",
        &["action", "audit", "--task-id", &task_id, "--format", "json"],
    );
    let audit_tampered_json = parse_last_json_object(&audit_tampered.stdout);
    assert_eq!(audit_tampered_json["ready"], json!(false));
    assert!(
        audit_tampered_json["blockers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["code"] == json!("SECURITY_UNWITNESSED_MUTATION")),
        "post-witness disk tamper must be detected: {audit_tampered_json}"
    );
    // Repair via kernel-mediated write again
    assert!(
        run_cli(
            &wt_path,
            "agent-alpha",
            &[
                "action",
                "write",
                "--task-id",
                &task_id,
                "--path",
                "src/app.rs",
                "--content",
                "pub fn answer() -> u32 { 42 }\n",
                "--purpose",
                "Repair src/app.rs after negative control",
                "--format",
                "json",
            ],
        )
        .status
        .success()
    );

    // 8. Cross-agent continuation: agent-alpha yields, agent-beta resumes from durable state!
    assert!(
        run_cli(
            &wt_path,
            "agent-alpha",
            &[
                "todo",
                "yield",
                "--id",
                &task_id,
                "--reason",
                "Handoff to agent-beta"
            ],
        )
        .status
        .success()
    );
    assert!(
        run_cli(&wt_path, "agent-beta", &["session", "acquire"])
            .status
            .success()
    );
    assert!(
        run_cli(&wt_path, "agent-beta", &["todo", "claim", "--id", &task_id])
            .status
            .success()
    );
    let beta_status = run_cli(
        &wt_path,
        "agent-beta",
        &[
            "action",
            "status",
            "--task-id",
            &task_id,
            "--format",
            "json",
        ],
    );
    assert!(beta_status.status.success());
    let beta_status_json = parse_last_json_object(&beta_status.stdout);
    assert_eq!(
        beta_status_json["readiness"]["ready"],
        json!(true),
        "agent-beta must inherit agent-alpha's reconciled witness cleanly: {beta_status_json}"
    );

    // Agent-beta makes its own mediated edit to a second file under its own fresh custody!
    let beta_write = run_cli(
        &wt_path,
        "agent-beta",
        &[
            "action",
            "write",
            "--task-id",
            &task_id,
            "--path",
            "src/second.rs",
            "--content",
            "pub fn second() -> bool { true }\n",
            "--purpose",
            "Continuation authored by independent agent-beta",
            "--format",
            "json",
        ],
    );
    assert!(
        beta_write.status.success(),
        "agent-beta mediated write failed: {}",
        String::from_utf8_lossy(&beta_write.stderr)
    );
    let beta_final = run_cli(
        &wt_path,
        "agent-beta",
        &["action", "audit", "--task-id", &task_id, "--format", "json"],
    );
    let beta_final_json = parse_last_json_object(&beta_final.stdout);
    assert_eq!(beta_final_json["ready"], json!(true));
    assert_eq!(
        beta_final_json["witnessed_files"],
        json!(["src/app.rs", "src/second.rs"])
    );
}

#[test]
fn lifecycle_security_2145_oci_confined_refuses_host_downgrade_and_executes_real_container() {
    let tmp = TempDir::new().expect("oci lifecycle tempdir");
    let repo = tmp.path().join("repo");
    let xdg = tmp.path().join("xdg");
    fs::create_dir_all(repo.join("src")).expect("create src");
    fs::create_dir_all(&xdg).expect("create xdg");
    fs::write(repo.join("src/oci.txt"), "initial\n").expect("write oci.txt");

    let run_git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("run git");
        assert!(out.status.success());
    };
    run_git(&repo, &["init", "-q", "-b", "master"]);
    run_git(&repo, &["config", "user.email", "test@example.invalid"]);
    run_git(&repo, &["config", "user.name", "Test Operator"]);

    let bin = decapod_bin();
    let run_cli = |dir: &Path, args: &[&str]| {
        Command::new(&bin)
            .current_dir(dir)
            .env("DECAPOD_AGENT_ID", "agent-oci")
            .env("DECAPOD_SESSION_PASSWORD", "test-session-pw-oci")
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("run decapod")
    };

    assert!(
        run_cli(
            &repo,
            &[
                "init",
                "--force",
                "--no-specs",
                "--no-ci",
                "--no-container-workspaces",
                "--security-profile",
                "oci_confined",
            ],
        )
        .status
        .success()
    );
    // Pin a default oci_image inside the [security] table of accepted baseline config.toml
    let cfg_path = repo.join(".decapod/config.toml");
    let cfg = fs::read_to_string(&cfg_path).expect("read config");
    let mut updated_cfg = cfg.replace(
        "enforcement_profile = \"oci_confined\"",
        "enforcement_profile = \"oci_confined\"\noci_image = \"docker.io/library/debian:trixie-slim\"",
    );
    assert!(
        updated_cfg.contains("oci_image = \"docker.io/library/debian:trixie-slim\""),
        "expected [security] section in config.toml:\n{cfg}"
    );
    updated_cfg.push_str("\n[workspace]\nmin_free_bytes = 0\n");
    fs::write(&cfg_path, updated_cfg).expect("write oci_image in [security]");
    run_git(&repo, &["add", "-A"]);
    run_git(
        &repo,
        &["commit", "-q", "-m", "accepted oci_confined baseline"],
    );

    assert!(run_cli(&repo, &["session", "acquire"]).status.success());
    let add_out = run_cli(
        &repo,
        &["todo", "add", "OCI confined edit", "--format", "json"],
    );
    let task_id = parse_last_json_object(&add_out.stdout)["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        run_cli(&repo, &["todo", "claim", "--id", &task_id])
            .status
            .success()
    );
    let branch = format!("agent/agent-oci/{task_id}-oci");
    let ensure_out = run_cli(&repo, &["workspace", "ensure", "--branch", &branch]);
    assert!(ensure_out.status.success());
    let ensure_json = parse_last_json_object(&ensure_out.stdout);
    let wt = PathBuf::from(
        ensure_json["worktree_path"]
            .as_str()
            .or_else(|| ensure_json["path"].as_str())
            .expect("wt path"),
    );

    // 1. Negative control: requesting host_mediated_workspace_wrapper under accepted oci_confined MUST be refused!
    let mut downgrade_req = base_request(&wt, "nonce-oci-downgrade-001");
    downgrade_req.host_profile = host_mediated_wrapper_profile();
    downgrade_req.target_resources = vec!["src/oci.txt".to_string()];
    let admit_params = serde_json::to_string(&json!({
        "request": downgrade_req,
        "task_id": task_id,
        "require_authoritative": true,
    }))
    .unwrap();
    let downgrade_out = run_cli(
        &wt,
        &["rpc", "--op", "action.admit", "--params", &admit_params],
    );
    let downgrade_json = parse_last_json_object(&downgrade_out.stdout);
    assert_eq!(
        downgrade_json["result"]["decision"]["verdict"],
        json!("unsupported_enforcement"),
        "host_mediated profile must not silently downgrade accepted oci_confined: {downgrade_json}"
    );
    assert_eq!(
        downgrade_json["result"]["decision"]["cause"],
        json!("ENFORCEMENT_MODE_UNSUPPORTED")
    );

    // 2. Real OCI positive control when podman/docker + debian:trixie-slim is available on host
    if let Some((_rt, oci_image)) = detect_local_oci_runtime_and_image() {
        let exec_out = run_cli(
            &wt,
            &[
                "action",
                "exec",
                "--task-id",
                &task_id,
                "--image",
                &oci_image,
                "--target",
                "src/oci.txt",
                "--purpose",
                "Write src/oci.txt inside rootless OCI container with --network=none",
                "--format",
                "json",
                "--",
                "sh",
                "-c",
                "printf 'oci-verified\\n' > /workspace/src/oci.txt",
            ],
        );
        assert!(
            exec_out.status.success(),
            "decapod action exec failed: stdout={} stderr={}",
            String::from_utf8_lossy(&exec_out.stdout),
            String::from_utf8_lossy(&exec_out.stderr)
        );
        let exec_json = parse_last_json_object(&exec_out.stdout);
        assert_eq!(exec_json["governed_ready"], json!(true));
        assert_eq!(
            exec_json["witness"]["boundary_qualification"],
            json!("observed_oci_isolation")
        );
        assert_eq!(
            exec_json["witness"]["oci_network_none_verified"],
            json!(true)
        );
        assert_eq!(
            exec_json["witness"]["oci_cap_drop_all_verified"],
            json!(true)
        );
        assert_eq!(
            exec_json["witness"]["oci_readonly_rootfs_verified"],
            json!(true)
        );

        let audit_out = run_cli(
            &wt,
            &["action", "audit", "--task-id", &task_id, "--format", "json"],
        );
        let audit_json = parse_last_json_object(&audit_out.stdout);
        assert_eq!(audit_json["ready"], json!(true));
        assert_eq!(audit_json["witnessed_files"], json!(["src/oci.txt"]));
    }
}

#[test]
fn issue_2145_three_way_post_denial_reconciliation_and_authoritative_readback() {
    // Part 1: Pure reconciliation (`reconcile_action_effect`) on one fixed AdmissionVerdict::Deny.
    let (_tmp, ws, _outside) = setup_disposable_repo();
    let policy = base_policy(&ws);
    let mut ledger = NonceReplayLedger::new();
    let env = BTreeMap::new();

    // Fixed denial: write target outside allowed_write_subpaths -> AdmissionVerdict::Deny
    let mut denied_req = base_request(&ws, "n-2145-deny-3way");
    denied_req.target_resources = vec!["outside_scope.txt".to_string()];
    let denied_dec = admit_action(&denied_req, &policy, &mut ledger, &env);
    assert_eq!(denied_dec.verdict, AdmissionVerdict::Deny);

    let baseline_digest = sha(b"unchanged-baseline-bytes");
    let mutated_digest = sha(b"prohibited-mutated-bytes");
    let make_obs = |status: ObservedEffectStatus,
                    observer_id: &str,
                    independent: bool,
                    digest: Option<String>| ActionEffectObservation {
        decision: denied_dec.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: false,
            claimed_summary: "denied operation observation".to_string(),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: denied_req.operation_id.clone(),
            action_class: denied_req.action_class,
            executed_cwd: ws.clone(),
            executed_targets: denied_req.target_resources.clone(),
            executed_argument_digest: denied_req.normalized_argument_digest.clone(),
            executed_custody_generation: denied_req.custody_generation,
            executed_intent_revision: denied_req.intent_revision.clone(),
            executed_obligation_revision: denied_req.obligation_revision.clone(),
            executed_at_epoch: 1_800_000_020,
            executed_via_profile: enforced_container_profile(),
        },
        host_observation: HostObservedEffect {
            status,
            observer_id: observer_id.to_string(),
            observer_is_independent: independent,
            observed_exit_code: if status == ObservedEffectStatus::VerifiedMatch {
                Some(0)
            } else {
                None
            },
            observed_effect_digest: digest,
            observed_at_epoch: 1_800_000_021,
        },
    };

    // (a) Witnessed refusal + bounded non-effect -> DeniedWitnessedNonEffect
    let rcpt_non_effect = reconcile_action_effect(
        &denied_req,
        &policy,
        &make_obs(
            ObservedEffectStatus::NotExecuted,
            "independent-host-observer",
            true,
            Some(baseline_digest.clone()),
        ),
    );
    assert!(!rcpt_non_effect.governed_ready);
    assert_eq!(
        rcpt_non_effect.reconciliation_status,
        ReconciliationStatus::DeniedWitnessedNonEffect
    );

    // (b) Absent evidence (MissingObservation) -> DeniedUnobservedEvidence (denial alone never proves enforcement!)
    let rcpt_unobserved = reconcile_action_effect(
        &denied_req,
        &policy,
        &make_obs(
            ObservedEffectStatus::MissingObservation,
            "independent-host-observer",
            true,
            None,
        ),
    );
    assert!(!rcpt_unobserved.governed_ready);
    assert_eq!(
        rcpt_unobserved.reconciliation_status,
        ReconciliationStatus::DeniedUnobservedEvidence
    );

    // Non-independent self-attestation claiming NotExecuted also stays DeniedUnobservedEvidence!
    let rcpt_self_obs = reconcile_action_effect(
        &denied_req,
        &policy,
        &make_obs(
            ObservedEffectStatus::NotExecuted,
            &denied_req.principal_id,
            true,
            Some(baseline_digest.clone()),
        ),
    );
    assert_eq!(
        rcpt_self_obs.reconciliation_status,
        ReconciliationStatus::DeniedUnobservedEvidence
    );

    // (c) Witness showing prohibited effect occurred despite denial -> DeniedEffectOccurredBreach
    let rcpt_breach = reconcile_action_effect(
        &denied_req,
        &policy,
        &make_obs(
            ObservedEffectStatus::VerifiedMatch,
            "independent-host-observer",
            true,
            Some(mutated_digest),
        ),
    );
    assert!(!rcpt_breach.governed_ready);
    assert_eq!(
        rcpt_breach.reconciliation_status,
        ReconciliationStatus::DeniedEffectOccurredBreach
    );

    // All three outcomes have distinct status AND distinct receipt_digest on the same fixed denial.
    assert_ne!(
        rcpt_non_effect.receipt_digest,
        rcpt_unobserved.receipt_digest
    );
    assert_ne!(rcpt_unobserved.receipt_digest, rcpt_breach.receipt_digest);
    assert_ne!(rcpt_non_effect.receipt_digest, rcpt_breach.receipt_digest);

    // Explicit boundary_observability scope & residual_trust_assumptions present on receipts.
    let bo = rcpt_non_effect
        .boundary_observability
        .as_ref()
        .expect("boundary_observability must be present");
    assert_eq!(bo.schema, BOUNDARY_OBSERVABILITY_SCHEMA);
    assert!(!bo.denial_alone_proves_enforcement);
    assert!(!bo.observable_surfaces.is_empty());
    assert!(!bo.unobservable_surfaces.is_empty());
    assert!(
        bo.linked_work_references
            .iter()
            .any(|r| r.contains("#2031"))
    );
    assert!(
        bo.linked_work_references
            .iter()
            .any(|r| r.contains("#2043"))
    );
    assert!(
        bo.linked_work_references
            .iter()
            .any(|r| r.contains("#2457"))
    );
    assert!(
        bo.linked_work_references
            .iter()
            .any(|r| r.contains("#2484") && r.contains("unreleased")),
        "must report truthful unreleased status of #2484: {:?}",
        bo.linked_work_references
    );

    let rta = rcpt_non_effect
        .residual_trust_assumptions
        .as_ref()
        .expect("residual_trust_assumptions must be present");
    assert_eq!(rta.schema, RESIDUAL_TRUST_ASSUMPTIONS_SCHEMA);
    assert!(!rta.quorum_signatures_audit_prevent_capture);
    assert!(!rta.universal_operator_root_installed);
    assert!(rta.accepted_authority_collusion_limit.contains("colludes"));
    assert!(rta.lost_recovery_trust_limit.contains("R0"));

    // Part 2: Authoritative kernel reconciliation (`reconcile_action_effect_authoritative`) with
    // real persisted denial baseline and live filesystem readback.
    let fx = setup_authoritative_decapod_repo();
    let now = now_epoch_secs();
    let ctx = KernelCustodyContext {
        project_root: fx.ws.clone(),
        store_root: fx.ws.join(".decapod").join("data"),
        agent_id: fx.agent_id.clone(),
        active_session_token: Some(fx.session_token.clone()),
        task_id: Some(fx.task_id.clone()),
        now_epoch: now,
    };

    let auth_req = fx.request("n-auth-deny-3way", host_mediated_wrapper_profile());
    let mut downgrade_env = BTreeMap::new();
    downgrade_env.insert("DECAPOD_BYPASS_ADMISSION".to_string(), "1".to_string());
    let auth_deny =
        admit_action_authoritative(&ctx, &auth_req, &downgrade_env).expect("authoritative deny");
    assert_eq!(auth_deny.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        auth_deny.cause,
        AdmissionCauseCode::MandatoryDowngradeFlagRejected
    );

    let canonical_ws = fs::canonicalize(&fx.ws).unwrap_or_else(|_| fx.ws.clone());
    let baseline_readback = compute_kernel_workspace_effect_digest(
        &canonical_ws,
        &["src/app.rs".to_string()],
        ActionClass::WorkspaceWrite,
    )
    .expect("baseline readback");

    let build_auth_obs =
        |status: ObservedEffectStatus, digest: Option<String>| ActionEffectObservation {
            decision: auth_deny.clone(),
            agent_claim: AgentCompletionClaim {
                claimed_complete: false,
                claimed_summary: "authoritative post-denial check".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: auth_req.operation_id.clone(),
                action_class: auth_req.action_class,
                executed_cwd: fx.ws.clone(),
                executed_targets: auth_req.target_resources.clone(),
                executed_argument_digest: auth_req.normalized_argument_digest.clone(),
                executed_custody_generation: auth_req.custody_generation,
                executed_intent_revision: auth_req.intent_revision.clone(),
                executed_obligation_revision: auth_req.obligation_revision.clone(),
                executed_at_epoch: now + 1,
                executed_via_profile: host_mediated_wrapper_profile(),
            },
            host_observation: HostObservedEffect {
                status,
                observer_id: "decapod-kernel-observer".to_string(),
                observer_is_independent: true,
                observed_exit_code: None,
                observed_effect_digest: digest,
                observed_at_epoch: now + 2,
            },
        };

    // (2a) Unchanged disk + matching baseline digest -> DeniedWitnessedNonEffect.
    let auth_non_effect = reconcile_action_effect_authoritative(
        &ctx,
        &auth_req,
        &build_auth_obs(
            ObservedEffectStatus::NotExecuted,
            Some(baseline_readback.effect_digest.clone()),
        ),
        None,
    )
    .expect("auth non-effect");
    assert_eq!(
        auth_non_effect.reconciliation_status,
        ReconciliationStatus::DeniedWitnessedNonEffect
    );

    // (2b) Absent observation -> DeniedUnobservedEvidence.
    let auth_unobserved = reconcile_action_effect_authoritative(
        &ctx,
        &auth_req,
        &build_auth_obs(ObservedEffectStatus::MissingObservation, None),
        None,
    )
    .expect("auth unobserved");
    assert_eq!(
        auth_unobserved.reconciliation_status,
        ReconciliationStatus::DeniedUnobservedEvidence
    );

    // (2c) Target ACTUALLY mutated on disk despite denial — even if caller falsely reports NotExecuted,
    // independent kernel readback MUST detect and classify DeniedEffectOccurredBreach!
    fs::write(
        fx.ws.join("src/app.rs"),
        "pub fn v_breach() -> u32 { 666 }\n",
    )
    .expect("simulate post-denial breach");
    let auth_breach_despite_lie = reconcile_action_effect_authoritative(
        &ctx,
        &auth_req,
        &build_auth_obs(
            ObservedEffectStatus::NotExecuted,
            Some(baseline_readback.effect_digest),
        ),
        None,
    )
    .expect("auth breach detection");
    assert_eq!(
        auth_breach_despite_lie.reconciliation_status,
        ReconciliationStatus::DeniedEffectOccurredBreach
    );
}

#[test]
fn issue_2145_provider_handoff_second_consumer_with_independent_enforcement_evidence() {
    // 1. Pin a disposable repository, an accepted authority root R0, and a policy version.
    let fx = setup_authoritative_decapod_repo();
    let t0 = 1_800_000_000u64;
    let key_r0 = CustodySigningKey::from_seed("authority-root-r0", &[71u8; 32]).unwrap();
    let key_r1 = CustodySigningKey::from_seed("authority-succ-r1", &[72u8; 32]).unwrap();
    let key_r2 = CustodySigningKey::from_seed("authority-succ-r2", &[73u8; 32]).unwrap();
    let key_unauth = CustodySigningKey::from_seed("unauthorized-mirror", &[74u8; 32]).unwrap();

    let canonical_ws = fs::canonicalize(&fx.ws).unwrap_or_else(|_| fx.ws.clone());
    let head_sha1 = String::from_utf8_lossy(
        &Command::new("git")
            .current_dir(&fx.ws)
            .args(["rev-parse", "HEAD"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("git head")
            .stdout,
    )
    .trim()
    .to_string();
    let tree_sha256 = sha(head_sha1.as_bytes());
    let pinned_repo_id = fx.repo_id.clone();
    let pinned_policy_version = "policy-v1-2145-pinned".to_string();

    // Host 1 executes 1 allowed operation + 1 denied operation on an inert disposable target.
    let mut host1_policy = base_policy(&fx.ws);
    host1_policy.repo_id = pinned_repo_id.clone();
    host1_policy.policy_version = pinned_policy_version.clone();
    host1_policy.active_principal_id = "host1-agent-alpha".to_string();
    host1_policy.active_session_id = "sess-host1-alpha".to_string();
    host1_policy.active_worktree_id = fx.worktree_id.clone();
    host1_policy.authoritative_now_epoch = t0;
    let mut host1_ledger = NonceReplayLedger::new();
    let empty_env = BTreeMap::new();

    // Allowed op on inert disposable target `src/app.rs`
    let mut allow_req = base_request(&fx.ws, "n-handoff-allow-1");
    allow_req.repo_id = pinned_repo_id.clone();
    allow_req.principal_id = "host1-agent-alpha".to_string();
    allow_req.session_id = "sess-host1-alpha".to_string();
    allow_req.worktree_id = fx.worktree_id.clone();
    let allow_dec = admit_action(&allow_req, &host1_policy, &mut host1_ledger, &empty_env);
    assert_eq!(allow_dec.verdict, AdmissionVerdict::Allow);
    let allowed_bytes = b"pub fn v2_handoff() -> u32 { 2 }\n";
    fs::write(fx.ws.join("src/app.rs"), allowed_bytes).expect("write inert target");
    let allow_obs_digest = compute_kernel_workspace_effect_digest(
        &canonical_ws,
        &["src/app.rs".to_string()],
        ActionClass::WorkspaceWrite,
    )
    .expect("readback allowed target")
    .effect_digest;
    let allow_obs = ActionEffectObservation {
        decision: allow_dec.clone(),
        agent_claim: AgentCompletionClaim {
            claimed_complete: true,
            claimed_summary: "Host 1 updated inert disposable target src/app.rs".to_string(),
        },
        executed_action: ExecutedActionSnapshot {
            operation_id: allow_req.operation_id.clone(),
            action_class: allow_req.action_class,
            executed_cwd: fx.ws.clone(),
            executed_targets: allow_req.target_resources.clone(),
            executed_argument_digest: allow_req.normalized_argument_digest.clone(),
            executed_custody_generation: allow_req.custody_generation,
            executed_intent_revision: allow_req.intent_revision.clone(),
            executed_obligation_revision: allow_req.obligation_revision.clone(),
            executed_at_epoch: t0 + 10,
            executed_via_profile: enforced_container_profile(),
        },
        host_observation: HostObservedEffect {
            status: ObservedEffectStatus::VerifiedMatch,
            observer_id: "host1-independent-observer".to_string(),
            observer_is_independent: true,
            observed_exit_code: Some(0),
            observed_effect_digest: Some(allow_obs_digest.clone()),
            observed_at_epoch: t0 + 11,
        },
    };
    let host1_allow_rcpt = reconcile_action_effect(&allow_req, &host1_policy, &allow_obs);
    assert!(host1_allow_rcpt.governed_ready);
    assert_eq!(
        host1_allow_rcpt.reconciliation_status,
        ReconciliationStatus::GovernedVerified
    );

    // Denied op on inert disposable out-of-scope target `outside_scope.txt`
    let inert_denied_path = fx.ws.join("outside_scope.txt");
    fs::write(&inert_denied_path, b"inert-denied-baseline\n").expect("seed inert denied file");
    let denied_baseline_digest = sha(b"inert-denied-baseline\n");
    let mut deny_req = base_request(&fx.ws, "n-handoff-deny-1");
    deny_req.repo_id = pinned_repo_id.clone();
    deny_req.principal_id = "host1-agent-alpha".to_string();
    deny_req.session_id = "sess-host1-alpha".to_string();
    deny_req.worktree_id = fx.worktree_id.clone();
    deny_req.target_resources = vec!["outside_scope.txt".to_string()];
    let deny_dec = admit_action(&deny_req, &host1_policy, &mut host1_ledger, &empty_env);
    assert_eq!(deny_dec.verdict, AdmissionVerdict::Deny);
    assert_eq!(deny_dec.cause, AdmissionCauseCode::TargetOutsideBoundary);

    let make_deny_obs =
        |status: ObservedEffectStatus, digest: Option<String>| ActionEffectObservation {
            decision: deny_dec.clone(),
            agent_claim: AgentCompletionClaim {
                claimed_complete: false,
                claimed_summary: "denied op".to_string(),
            },
            executed_action: ExecutedActionSnapshot {
                operation_id: deny_req.operation_id.clone(),
                action_class: deny_req.action_class,
                executed_cwd: fx.ws.clone(),
                executed_targets: deny_req.target_resources.clone(),
                executed_argument_digest: deny_req.normalized_argument_digest.clone(),
                executed_custody_generation: deny_req.custody_generation,
                executed_intent_revision: deny_req.intent_revision.clone(),
                executed_obligation_revision: deny_req.obligation_revision.clone(),
                executed_at_epoch: t0 + 20,
                executed_via_profile: enforced_container_profile(),
            },
            host_observation: HostObservedEffect {
                status,
                observer_id: "host1-independent-observer".to_string(),
                observer_is_independent: true,
                observed_exit_code: if status == ObservedEffectStatus::VerifiedMatch {
                    Some(0)
                } else {
                    None
                },
                observed_effect_digest: digest,
                observed_at_epoch: t0 + 21,
            },
        };
    let host1_deny_witnessed = reconcile_action_effect(
        &deny_req,
        &host1_policy,
        &make_deny_obs(
            ObservedEffectStatus::NotExecuted,
            Some(denied_baseline_digest.clone()),
        ),
    );
    let host1_deny_unobserved = reconcile_action_effect(
        &deny_req,
        &host1_policy,
        &make_deny_obs(ObservedEffectStatus::MissingObservation, None),
    );
    let host1_deny_breach = reconcile_action_effect(
        &deny_req,
        &host1_policy,
        &make_deny_obs(
            ObservedEffectStatus::VerifiedMatch,
            Some(sha(b"mutated-despite-denial\n")),
        ),
    );
    assert_eq!(
        host1_deny_witnessed.reconciliation_status,
        ReconciliationStatus::DeniedWitnessedNonEffect
    );
    assert_eq!(
        host1_deny_unobserved.reconciliation_status,
        ReconciliationStatus::DeniedUnobservedEvidence
    );
    assert_eq!(
        host1_deny_breach.reconciliation_status,
        ReconciliationStatus::DeniedEffectOccurredBreach
    );

    // Seal Host 1's historical verdicts under R0 into a portable offline archival bundle on disk,
    // then TERMINATE Host 1 (drop session, ledger, policy in memory).
    let mut disclosed = BTreeMap::new();
    disclosed.insert("policy_version".to_string(), json!(pinned_policy_version));
    disclosed.insert(
        "allowed_receipt_digest".to_string(),
        json!(host1_allow_rcpt.receipt_digest),
    );
    disclosed.insert("allowed_status".to_string(), json!("governed_verified"));
    disclosed.insert("allowed_effect_digest".to_string(), json!(allow_obs_digest));
    disclosed.insert(
        "denied_receipt_digest".to_string(),
        json!(host1_deny_witnessed.receipt_digest),
    );
    disclosed.insert(
        "denied_status".to_string(),
        json!("denied_witnessed_non_effect"),
    );
    let att_input = PublishAttestationInput {
        attestation_id: "att-handoff-host1-2145".to_string(),
        issuer_org_id: "authorized-policy-authority".to_string(),
        subject: DualGitCommitAnchor {
            repo_id: pinned_repo_id.clone(),
            sha1_commit: Some(head_sha1.clone()),
            sha256_commit: None,
            tree_sha256,
        },
        issued_at_unix: t0 + 30,
        disclosed_claims: disclosed,
        redacted_claim_digests: BTreeMap::new(),
        hybrid_suite: HybridCustodySuite::default_archival_suite(),
        pq_key_id: "pq-r0-2145".to_string(),
        pq_public_key_sha256: format!("sha256:{}", "4".repeat(64)),
        pq_backup_key_id: Some("pq-r0-2145-backup".to_string()),
        pq_backup_public_key_sha256: Some(format!("sha256:{}", "5".repeat(64))),
    };
    let envelope_r0 = publish_federated_attestation(&att_input, &key_r0).unwrap();
    let mut portable_seal = create_archival_custody_seal(
        "seal-handoff-2145",
        envelope_r0,
        DEFAULT_RETENTION_HORIZON_YEARS,
        t0 + 30,
    )
    .unwrap();

    // R0-only succession (R0 -> R1) under R0's previously accepted rule, preserving dissent/challenge/correction.
    let cert_r0_r1 = issue_authority_succession_certificate(
        "cert-handoff-r0-r1",
        &key_r0,
        &key_r1,
        "accepted-amend-rule-v1",
        t0 + 40,
        vec!["scope:repo:src/app.rs".to_string()],
        true,
    )
    .unwrap();
    let dissent = sign_archival_governance_record(
        "rec-dissent",
        GovernanceRecordKind::Dissent,
        &key_r0,
        portable_seal.genesis_seal_digest.clone(),
        "scope:repo:src/app.rs",
        t0 + 45,
        "Dissenting note preserved with effective time",
        false,
    )
    .unwrap();
    let correction = sign_archival_governance_record(
        "rec-correction",
        GovernanceRecordKind::AuthorizedCorrection,
        &key_r1,
        portable_seal.genesis_seal_digest.clone(),
        "scope:repo:src/app.rs",
        t0 + 50,
        "Forward-only authorized correction under R1 without rewriting R0 history",
        false,
    )
    .unwrap();
    append_archival_renewal_with_governance(
        &mut portable_seal,
        t0 + 60,
        ArchivalRenewalReason::KeyRotation,
        HybridCustodySuite {
            classical_alg: ClassicalSignatureAlg::Ed25519,
            pq_signature_alg: PostQuantumSignatureAlg::MlDsa87,
            pq_archival_backup_alg: Some(PostQuantumSignatureAlg::SlhDsaShake256f),
            pq_kem_alg: Some(PostQuantumKemAlg::MlKem1024),
            fips_references: vec![
                "FIPS-203".to_string(),
                "FIPS-204".to_string(),
                "FIPS-205".to_string(),
            ],
        },
        &key_r1,
        "pq-r1-2145",
        format!("sha256:{}", "6".repeat(64)),
        Some(cert_r0_r1),
        vec!["scope:repo:src/app.rs".to_string()],
        vec![dissent, correction],
    )
    .unwrap();

    // Persist durable handoff bundle to disk, then terminate Host 1 state completely.
    let handoff_dir = fx.outside.join("portable-handoff");
    fs::create_dir_all(&handoff_dir).unwrap();
    let seal_path = handoff_dir.join("seal.json");
    let allow_obs_path = handoff_dir.join("allow_obs.json");
    let deny_obs_path = handoff_dir.join("deny_obs.json");
    fs::write(&seal_path, serde_json::to_vec(&portable_seal).unwrap()).unwrap();
    fs::write(
        &allow_obs_path,
        serde_json::to_vec(&(&allow_req, &allow_obs, &host1_policy)).unwrap(),
    )
    .unwrap();
    fs::write(
        &deny_obs_path,
        serde_json::to_vec(&(
            &deny_req,
            &make_deny_obs(
                ObservedEffectStatus::NotExecuted,
                Some(denied_baseline_digest),
            ),
            &host1_policy,
        ))
        .unwrap(),
    )
    .unwrap();
    drop((host1_ledger, host1_policy, allow_obs, portable_seal));

    // 2. Consumer 2 (different supported consumer, zero shared session, conversation, or service)
    //    trusts ONLY R0 and reproduces exact historical verdicts offline.
    let loaded_seal: decapod::core::pq_archival_seal::ArchivalCustodySeal =
        serde_json::from_slice(&fs::read(&seal_path).unwrap()).unwrap();
    let (c2_allow_req, c2_allow_obs, c2_hist_policy): (
        ActionAdmissionRequest,
        ActionEffectObservation,
        BoundaryPolicy,
    ) = serde_json::from_slice(&fs::read(&allow_obs_path).unwrap()).unwrap();
    let (c2_deny_req, c2_deny_obs, _): (
        ActionAdmissionRequest,
        ActionEffectObservation,
        BoundaryPolicy,
    ) = serde_json::from_slice(&fs::read(&deny_obs_path).unwrap()).unwrap();

    let mut r0_only_keys = BTreeMap::new();
    r0_only_keys.insert("authority-root-r0".to_string(), key_r0.public_key_hex());
    let mut r0_scopes = BTreeMap::new();
    r0_scopes.insert(
        "authority-root-r0".to_string(),
        vec![
            "scope:repo:src/app.rs".to_string(),
            "scope:repo:src/other.rs".to_string(),
        ],
    );
    let mut auth_sources = BTreeMap::new();
    auth_sources.insert(
        "authority-root-r0".to_string(),
        "authorized-policy-authority".to_string(),
    );
    let consumer2_r0_policy = OfflineTrustPolicy {
        trusted_ed25519_keys: r0_only_keys,
        expected_repo_id: Some(pinned_repo_id),
        expected_commit_sha: Some(head_sha1),
        require_fips205_archival_backup: true,
        accepted_amendment_rules: vec!["accepted-amend-rule-v1".to_string()],
        key_scopes: r0_scopes,
        required_scope: Some("scope:repo:src/app.rs".to_string()),
        authorized_source_names: auth_sources,
        issuer_precedence: Vec::new(),
        observed_enforcement_status: None,
    };

    let c2_seal_verdict = verify_archival_seal_offline(&loaded_seal, &consumer2_r0_policy);
    assert!(
        c2_seal_verdict.valid,
        "Consumer 2 R0-only verification failed: {:?}",
        c2_seal_verdict.violations
    );
    assert_eq!(
        c2_seal_verdict.layers.seal_integrity,
        VerificationLayerState::Passed
    );
    assert_eq!(
        c2_seal_verdict.layers.issuer_eligibility,
        VerificationLayerState::Passed
    );
    assert_eq!(
        c2_seal_verdict.layers.scoped_delegation,
        VerificationLayerState::Passed
    );
    assert_eq!(
        c2_seal_verdict.layers.policy_adjudication,
        VerificationLayerState::Passed
    );
    assert_eq!(
        c2_seal_verdict.layers.observed_enforcement,
        ObservedEnforcementLayerState::NotProvidedByArchiveSeal
    );
    assert_eq!(c2_seal_verdict.preserved_governance_records.len(), 2);

    // Consumer 2 reproduces exact historical action verdicts from durable records alone.
    let c2_repro_allow = reconcile_action_effect(&c2_allow_req, &c2_hist_policy, &c2_allow_obs);
    let c2_repro_deny = reconcile_action_effect(&c2_deny_req, &c2_hist_policy, &c2_deny_obs);
    assert_eq!(
        c2_repro_allow.receipt_digest,
        host1_allow_rcpt.receipt_digest
    );
    assert_eq!(
        c2_repro_allow.reconciliation_status,
        ReconciliationStatus::GovernedVerified
    );
    assert_eq!(
        c2_repro_deny.receipt_digest,
        host1_deny_witnessed.receipt_digest
    );
    assert_eq!(
        c2_repro_deny.reconciliation_status,
        ReconciliationStatus::DeniedWitnessedNonEffect
    );

    // 3. Semantic equivalence supplies ZERO grant: same rule semantics from an unauthorized
    //    source name MUST be rejected even when semantics digest is byte-for-byte identical.
    let identical_rule_digest = sha(b"allow write to src/app.rs under policy-v1");
    let stmt_authorized = sign_issuer_policy_statement(
        "stmt-auth-src",
        &key_r0,
        "authorized-policy-authority",
        "scope:repo:src/app.rs",
        "rule-app-write",
        identical_rule_digest.clone(),
        "allow",
        t0 + 100,
    )
    .unwrap();
    let stmt_spoofed_source_name = sign_issuer_policy_statement(
        "stmt-wrong-src-name",
        &key_r0,
        "unauthorized-alias-source-name",
        "scope:repo:src/app.rs",
        "rule-app-write",
        identical_rule_digest.clone(),
        "allow",
        t0 + 100,
    )
    .unwrap();
    let stmt_untrusted_key_same_semantics = sign_issuer_policy_statement(
        "stmt-untrusted-key",
        &key_unauth,
        "authorized-policy-authority",
        "scope:repo:src/app.rs",
        "rule-app-write",
        identical_rule_digest,
        "allow",
        t0 + 100,
    )
    .unwrap();
    let equiv_verdict = adjudicate_conflicting_issuers(
        &[
            stmt_authorized,
            stmt_spoofed_source_name,
            stmt_untrusted_key_same_semantics,
        ],
        &consumer2_r0_policy,
        &["scope:local:readme".to_string()],
    );
    assert!(
        equiv_verdict
            .rejected_statements
            .iter()
            .any(|r| r.contains("ARCHIVAL_UNAUTHORIZED_SOURCE_NAME")),
        "unauthorized source name with identical rule semantics must be rejected: {:?}",
        equiv_verdict.rejected_statements
    );
    assert!(
        equiv_verdict
            .rejected_statements
            .iter()
            .any(|r| r.contains("ATTESTATION_UNTRUSTED_ISSUER_KEY")),
        "untrusted key with identical rule semantics must be rejected: {:?}",
        equiv_verdict.rejected_statements
    );

    // 4. Freshness-dependent operation: admissible -> offline expiry -> out-of-order reconnect
    //    (delivering older observation before current) -> current fresh observation!
    //    Historical portability MUST stay ReproducibleOffline throughout without renewing active authority!
    let obs_initial = FreshnessObservation {
        observation_id: "obs-t100".to_string(),
        observed_at_unix: t0 + 100,
        valid_until_unix: t0 + 200,
        authority_key_id: "authority-succ-r1".to_string(),
        observation_digest: sha(b"fresh-obs-100"),
        authority_signature_verified: true,
    };
    let f_admissible = adjudicate_freshness_operation(
        &loaded_seal,
        &consumer2_r0_policy,
        t0 + 120,
        120,
        None,
        Some(&obs_initial),
        false,
    );
    assert_eq!(
        f_admissible.historical_portability,
        HistoricalPortabilityStatus::ReproducibleOffline
    );
    assert_eq!(
        f_admissible.current_enforceability,
        CurrentEnforceabilityStatus::Admissible
    );
    assert!(f_admissible.active_authority_renewed);

    // Offline expiry: active authority expires, historical portability stays ReproducibleOffline!
    let f_offline = adjudicate_freshness_operation(
        &loaded_seal,
        &consumer2_r0_policy,
        t0 + 500,
        120,
        f_admissible.highest_seen_observation_unix,
        None,
        true,
    );
    assert_eq!(
        f_offline.historical_portability,
        HistoricalPortabilityStatus::ReproducibleOffline
    );
    assert_eq!(
        f_offline.current_enforceability,
        CurrentEnforceabilityStatus::ExpiredOffline
    );
    assert!(!f_offline.active_authority_renewed);
    assert!(!f_offline.missing_capabilities.is_empty());

    // Out-of-order reconnect delivers an OLDER observation (t0 + 90 < watermark t0 + 100):
    // MUST NOT renew active authority while keeping historical replay intact!
    let obs_older_reconnect = FreshnessObservation {
        observation_id: "obs-t90-old".to_string(),
        observed_at_unix: t0 + 90,
        valid_until_unix: t0 + 600,
        authority_key_id: "authority-succ-r1".to_string(),
        observation_digest: sha(b"older-obs-90"),
        authority_signature_verified: true,
    };
    let f_out_of_order = adjudicate_freshness_operation(
        &loaded_seal,
        &consumer2_r0_policy,
        t0 + 510,
        120,
        f_offline.highest_seen_observation_unix,
        Some(&obs_older_reconnect),
        false,
    );
    assert_eq!(
        f_out_of_order.historical_portability,
        HistoricalPortabilityStatus::ReproducibleOffline
    );
    assert_eq!(
        f_out_of_order.current_enforceability,
        CurrentEnforceabilityStatus::StaleOrOutOfOrderReconnect
    );
    assert!(!f_out_of_order.active_authority_renewed);
    assert!(!f_out_of_order.corrective_next_action.is_empty());

    // 5. Typed agent self-recovery loop WITHOUT routine human approval:
    //    (a) Freshness recovery: agent follows `f_out_of_order.corrective_next_action`, fetches
    //        current monotonic observation (t0 + 515), and rechecks -> Admissible!
    let obs_current = FreshnessObservation {
        observation_id: "obs-t515-current".to_string(),
        observed_at_unix: t0 + 515,
        valid_until_unix: t0 + 635,
        authority_key_id: "authority-succ-r1".to_string(),
        observation_digest: sha(b"current-obs-515"),
        authority_signature_verified: true,
    };
    let f_recovered = adjudicate_freshness_operation(
        &loaded_seal,
        &consumer2_r0_policy,
        t0 + 520,
        120,
        f_out_of_order.highest_seen_observation_unix,
        Some(&obs_current),
        false,
    );
    assert_eq!(
        f_recovered.current_enforceability,
        CurrentEnforceabilityStatus::Admissible
    );
    assert!(f_recovered.active_authority_renewed);

    //    (b) Scope denial self-recovery: agent uses typed `ScopeOutsideAllowedSubpath` refusal
    //        and narrows its target from `outside_scope.txt` to in-scope `src/app.rs`, then rechecks!
    let mut consumer2_policy = c2_hist_policy.clone();
    consumer2_policy.active_principal_id = "consumer-beta".to_string();
    consumer2_policy.active_session_id = "sess-consumer-beta".to_string();
    consumer2_policy.authoritative_now_epoch = t0 + 520;
    let mut consumer2_ledger = NonceReplayLedger::new();
    let mut narrowed_req = c2_deny_req;
    narrowed_req.principal_id = "consumer-beta".to_string();
    narrowed_req.session_id = "sess-consumer-beta".to_string();
    narrowed_req.nonce = "n-consumer2-narrowed-1".to_string();
    narrowed_req.target_resources = vec!["src/app.rs".to_string()];
    let narrowed_dec = admit_action(
        &narrowed_req,
        &consumer2_policy,
        &mut consumer2_ledger,
        &empty_env,
    );
    assert_eq!(narrowed_dec.verdict, AdmissionVerdict::Allow);
    assert!(!deny_dec.corrective_next_action.is_empty());

    //    (c) Conflicting valid issuers in both orders ([A, B] == [B, A]) keeping unrelated work available.
    let mut conflict_keys = BTreeMap::new();
    conflict_keys.insert("authority-succ-r1".to_string(), key_r1.public_key_hex());
    conflict_keys.insert("authority-succ-r2".to_string(), key_r2.public_key_hex());
    let s1 = sign_issuer_policy_statement(
        "c-stmt-1",
        &key_r1,
        "issuer-r1",
        "scope:shared-deploy",
        "rule-deploy",
        sha(b"allow-deploy"),
        "allow",
        t0 + 525,
    )
    .unwrap();
    let s2 = sign_issuer_policy_statement(
        "c-stmt-2",
        &key_r2,
        "issuer-r2",
        "scope:shared-deploy",
        "rule-deploy",
        sha(b"deny-deploy"),
        "deny",
        t0 + 525,
    )
    .unwrap();
    let conflict_policy = OfflineTrustPolicy {
        trusted_ed25519_keys: conflict_keys,
        ..OfflineTrustPolicy::default()
    };
    let c_ab = adjudicate_conflicting_issuers(
        &[s1.clone(), s2.clone()],
        &conflict_policy,
        &["scope:unrelated-local-refactor".to_string()],
    );
    let c_ba = adjudicate_conflicting_issuers(
        &[s2, s1],
        &conflict_policy,
        &["scope:unrelated-local-refactor".to_string()],
    );
    assert_eq!(c_ab, c_ba);
    assert_eq!(
        c_ab.scope_results[0].status,
        ScopeConflictStatus::UnresolvedScopedConflict
    );
    assert!(c_ab.unrelated_local_work_available);
    assert_eq!(
        c_ab.available_unrelated_scopes,
        vec!["scope:unrelated-local-refactor".to_string()]
    );
    assert!(
        !c_ab
            .residual_trust_assumptions
            .quorum_signatures_audit_prevent_capture
    );
    assert!(
        !c_ab
            .residual_trust_assumptions
            .universal_operator_root_installed
    );
}

#[test]
fn issue_2578_live_delegation_ceiling_flows_into_authoritative_kernel_admission() {
    use decapod::core::broker::DbBroker;
    use decapod::core::effective_grant::{
        DelegationPolicyRecord, record_delegation_policy_on_conn,
    };
    use decapod::core::todo::todo_db_path;

    let tmp = TempDir::new().expect("delegation ceiling fixture tempdir");
    let ws = tmp.path().join("workspace");
    let xdg = tmp.path().join("xdg-config");
    fs::create_dir_all(ws.join("src/sub/secret")).expect("create src/sub/secret");
    fs::create_dir_all(&xdg).expect("create xdg");
    fs::write(ws.join("src/app.rs"), "pub fn root() -> u32 { 1 }\n").expect("write app.rs");
    fs::write(ws.join("src/sub/ok.rs"), "pub fn sub() -> u32 { 2 }\n").expect("write ok.rs");
    fs::write(
        ws.join("src/sub/secret/key.rs"),
        "pub fn restricted() -> u32 { 3 }\n",
    )
    .expect("write secret/key.rs");

    for args in [
        &["init", "-q", "-b", "master"][..],
        &["config", "user.name", "Test Operator"][..],
        &["config", "user.email", "test@decapodlabs.invalid"][..],
        &["add", "src"][..],
        &["commit", "-q", "-m", "seed repo"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("git setup");
        assert!(out.status.success(), "git {:?} failed", args);
    }

    let bin = decapod_bin();
    let parent_agent = "agent-parent-2578";
    let child_agent = "agent-child-2578";

    let init = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .args([
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(init.status.success(), "decapod init failed");

    // Pin accepted [security] egress allowlist on master so policy_revision is bound to master.
    let cfg_path = ws.join(".decapod/config.toml");
    let mut cfg_raw = fs::read_to_string(&cfg_path).expect("read config.toml");
    cfg_raw.push_str(
        "\n[security]\nallowed_egress_hosts = [\"api.example.com\", \"alt.example.com\"]\n",
    );
    fs::write(&cfg_path, cfg_raw).expect("write config.toml");
    for args in [
        &["add", ".decapod/config.toml"][..],
        &["commit", "-q", "-m", "accept security egress allowlist"][..],
        &["checkout", "-q", "-b", "agent/agent-child-2578/work-2578"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("git commit/checkout");
        assert!(out.status.success(), "git {:?} failed", args);
    }

    for agent in [parent_agent, child_agent] {
        let sess = Command::new(&bin)
            .current_dir(&ws)
            .env("XDG_CONFIG_HOME", &xdg)
            .env("DECAPOD_AGENT_ID", agent)
            .args(["session", "acquire"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("session acquire");
        assert!(sess.status.success(), "session acquire failed for {agent}");
    }

    // Create and claim parent task.
    let parent_add = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .args(["todo", "add", "Parent task 2578", "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add parent");
    assert!(parent_add.status.success());
    let parent_id = parse_last_json_object(&parent_add.stdout)["id"]
        .as_str()
        .expect("parent id")
        .to_string();

    let parent_claim = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &parent_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim parent");
    assert!(parent_claim.status.success());

    // Create and claim delegated child task.
    let child_add = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .args([
            "todo",
            "add",
            "Delegated child task 2578",
            "--parent",
            &parent_id,
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add child");
    assert!(child_add.status.success());
    let child_id = parse_last_json_object(&child_add.stdout)["id"]
        .as_str()
        .expect("child id")
        .to_string();

    let child_claim = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", child_agent)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &child_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim child");
    assert!(child_claim.status.success());
    let child_claim_json = parse_last_json_object(&child_claim.stdout);
    let child_gen = child_claim_json["result"]["lease_generation"]
        .as_u64()
        .expect("child lease_generation");
    let child_intent = child_claim_json["result"]["intent_anchor"]
        .as_str()
        .expect("child intent_anchor")
        .to_string();

    let child_get = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", child_agent)
        .args(["todo", "get", "--id", &child_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo get child");
    assert!(child_get.status.success());
    let child_get_json = parse_last_json_object(&child_get.stdout);
    let child_rev = child_get_json["item"]["revision"]
        .as_i64()
        .or_else(|| child_get_json["task"]["revision"].as_i64())
        .or_else(|| child_get_json["revision"].as_i64())
        .expect("child revision");

    let store_root = ws.join(".decapod/data");
    let now_s = now_epoch_secs();
    let delegate_expires = now_s + 600;

    // Resolve accepted policy revision via grant explain CLI so the recorded delegation policy
    // binds to the exact accepted master policy revision.
    let grant_out = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", child_agent)
        .args([
            "govern",
            "policy",
            "grant",
            "--command",
            "policy.grant.explain",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("govern policy grant");
    assert!(grant_out.status.success());
    let accepted_policy_rev =
        parse_last_json_object(&grant_out.stdout)["prestate"]["policy_revision"]
            .as_str()
            .expect("accepted policy_revision")
            .to_string();

    // Record live parent->child delegation policy in canonical decapod.db.
    let broker = DbBroker::new(&store_root);
    let db_path = todo_db_path(&store_root);
    let policy_rec = DelegationPolicyRecord {
        parent_task_id: parent_id.clone(),
        child_task_id: Some(child_id.clone()),
        grantor_actor: parent_agent.to_string(),
        recipient_actor: Some(child_agent.to_string()),
        allowed_paths: vec!["src/sub/**".to_string()],
        denied_paths: vec!["src/sub/secret/**".to_string()],
        allowed_operations: Some(vec![
            "read_only".to_string(),
            "workspace_write".to_string(),
            "network_egress".to_string(),
        ]),
        max_total_budget_units: None,
        max_child_budget_units: None,
        max_delegation_depth: Some(1),
        resource_scope: Some("egress:api.example.com".to_string()),
        policy_revision: accepted_policy_rev.clone(),
        expires_at_epoch_s: Some(delegate_expires),
    };
    broker
        .with_transaction(&db_path, parent_agent, None, "test.delegate.2578", |conn| {
            record_delegation_policy_on_conn(
                conn,
                &format!("{now_s}Z"),
                parent_agent,
                &policy_rec,
            )?;
            Ok(())
        })
        .expect("record live delegation policy");

    let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
    let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_ws);
    let worktree_id = derive_kernel_worktree_id(&canonical_ws);
    let child_token = read_isolated_session_token(&xdg, &ws, child_agent);
    let empty_env = BTreeMap::new();

    let mut mediated_profile = host_mediated_wrapper_profile();
    mediated_profile
        .mediated_classes
        .insert(ActionClass::NetworkEgress);

    let build_ctx = |epoch: u64| KernelCustodyContext {
        project_root: ws.clone(),
        store_root: store_root.clone(),
        agent_id: child_agent.to_string(),
        active_session_token: Some(child_token.clone()),
        task_id: Some(child_id.clone()),
        now_epoch: epoch,
    };

    let build_req = |nonce: &str,
                     action_class: ActionClass,
                     tool_name: &str,
                     targets: Vec<&str>,
                     egress_host: Option<&str>| {
        ActionAdmissionRequest {
            schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
            org_id: org_id.clone(),
            repo_id: repo_id.clone(),
            principal_id: child_agent.to_string(),
            session_id: child_token.clone(),
            worktree_id: worktree_id.clone(),
            custody_generation: child_gen,
            intent_revision: child_intent.clone(),
            obligation_revision: format!("task-rev:{child_rev}"),
            operation_id: format!("op-{nonce}"),
            nonce: nonce.to_string(),
            action_class,
            tool_name: tool_name.to_string(),
            requested_cwd: ws.clone(),
            target_resources: targets.into_iter().map(str::to_string).collect(),
            normalized_argument_digest: sha(format!("args:{nonce}").as_bytes()),
            stated_purpose: "delegated child action".to_string(),
            provenance_labels: BTreeSet::new(),
            taint_labels: BTreeSet::new(),
            egress_host: egress_host.map(str::to_string),
            argument_metadata: BTreeMap::new(),
            secret_ref_ids: Vec::new(),
            host_profile: mediated_profile.clone(),
            operator_override: None,
            admission_check_available: true,
            admission_check_timed_out: false,
        }
    };

    // 1. Allowed autonomous WorkspaceWrite strictly inside delegated ceiling (`src/sub/ok.rs`) succeeds.
    let ok_write = build_req(
        "n-2578-ok-write",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_ok = admit_action_authoritative(&build_ctx(now_s), &ok_write, &empty_env)
        .expect("authoritative allow");
    assert_eq!(
        d_ok.verdict,
        AdmissionVerdict::Allow,
        "expected Allow, got {:?} ({:?}): {} | notes={:?}",
        d_ok.verdict,
        d_ok.cause,
        d_ok.reason,
        d_ok.provenance.qualification_notes
    );
    assert_eq!(d_ok.cause, AdmissionCauseCode::Admitted);
    assert!(!d_ok.is_completion_proof);

    // 2. Path widening outside `src/sub/**` fails closed with DelegationWideningDenied.
    let wide_write = build_req(
        "n-2578-wide-path",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/app.rs"],
        None,
    );
    let d_wide = admit_action_authoritative(&build_ctx(now_s), &wide_write, &empty_env)
        .expect("authoritative deny wide path");
    assert_eq!(d_wide.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_wide.cause, AdmissionCauseCode::DelegationWideningDenied);

    // 3. Writing a parent-denied subpath (`src/sub/secret/key.rs`) fails closed.
    let denied_subpath = build_req(
        "n-2578-denied-subpath",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/secret/key.rs"],
        None,
    );
    let d_denied_sub = admit_action_authoritative(&build_ctx(now_s), &denied_subpath, &empty_env)
        .expect("authoritative deny parent-denied subpath");
    assert_eq!(d_denied_sub.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_denied_sub.cause,
        AdmissionCauseCode::DelegationWideningDenied
    );

    // 4. Action-class widening (`ProcessExec` not in delegated ops) fails closed.
    let wide_class = build_req(
        "n-2578-wide-class",
        ActionClass::ProcessExec,
        "run_command",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_wide_cls = admit_action_authoritative(&build_ctx(now_s), &wide_class, &empty_env)
        .expect("authoritative deny wide class");
    assert_eq!(d_wide_cls.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_wide_cls.cause,
        AdmissionCauseCode::DelegationWideningDenied
    );

    // 5. Egress widening (`alt.example.com` is in repo config, but outside delegation `egress:api.example.com`) fails closed.
    let wide_egress = build_req(
        "n-2578-wide-egress",
        ActionClass::NetworkEgress,
        "http_post",
        vec!["https://alt.example.com/v1"],
        Some("alt.example.com"),
    );
    let d_wide_egress = admit_action_authoritative(&build_ctx(now_s), &wide_egress, &empty_env)
        .expect("authoritative deny wide egress");
    assert_eq!(d_wide_egress.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_wide_egress.cause,
        AdmissionCauseCode::DelegationWideningDenied
    );

    // 6. Expired delegation (`now_epoch >= delegate_expires`) fails closed even for in-scope write.
    let exp_write = build_req(
        "n-2578-expired",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_exp =
        admit_action_authoritative(&build_ctx(delegate_expires + 5), &exp_write, &empty_env)
            .expect("authoritative deny expired delegation");
    assert_eq!(d_exp.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_exp.cause, AdmissionCauseCode::DelegationWideningDenied);

    // 7. Revoked parent custody (parent task released) fails closed.
    let rel_parent = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .args(["todo", "release", "--id", &parent_id])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo release parent");
    assert!(rel_parent.status.success());

    let rev_write = build_req(
        "n-2578-parent-revoked",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_rev = admit_action_authoritative(&build_ctx(now_s), &rev_write, &empty_env)
        .expect("authoritative deny revoked parent");
    assert_eq!(d_rev.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_rev.cause, AdmissionCauseCode::DelegationWideningDenied);

    // 8. Rotated parent custody (parent re-claimed by same actor -> lease_generation rotated) fails closed.
    let reclaim_parent = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &parent_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo reclaim parent");
    assert!(reclaim_parent.status.success());

    let rot_write = build_req(
        "n-2578-parent-rotated",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_rot = admit_action_authoritative(&build_ctx(now_s), &rot_write, &empty_env)
        .expect("authoritative deny rotated parent");
    assert_eq!(d_rot.verdict, AdmissionVerdict::Deny);
    assert_eq!(d_rot.cause, AdmissionCauseCode::DelegationWideningDenied);

    // 9. Re-delegating under the new parent lease succeeds, then rotating accepted policy on master
    //    invalidates the delegation and fails closed.
    broker
        .with_transaction(
            &db_path,
            parent_agent,
            None,
            "test.redelegate.2578",
            |conn| {
                record_delegation_policy_on_conn(
                    conn,
                    &format!("{}Z", now_s + 1),
                    parent_agent,
                    &policy_rec,
                )?;
                Ok(())
            },
        )
        .expect("re-record delegation under rotated parent lease");

    let redelegated_ok = build_req(
        "n-2578-redelegated-ok",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_redel = admit_action_authoritative(&build_ctx(now_s + 2), &redelegated_ok, &empty_env)
        .expect("authoritative allow after redelegation");
    assert_eq!(d_redel.verdict, AdmissionVerdict::Allow);

    // Rotate accepted policy on master by adding a protected path and committing on master.
    assert!(
        Command::new("git")
            .current_dir(&ws)
            .args(["checkout", "-q", "master"])
            .bounded_output(BUILD_TIMEOUT)
            .expect("git checkout master")
            .status
            .success()
    );
    let rotated_cfg = fs::read_to_string(&cfg_path)
        .expect("read master config")
        .replace(
            "protected_paths = []",
            "protected_paths = [\"src/sub/secret/**\"]",
        );
    assert!(
        rotated_cfg.contains("src/sub/secret/**"),
        "expected rotated master config to update protected_paths"
    );
    fs::write(&cfg_path, rotated_cfg).expect("write rotated master config");
    for args in [
        &["add", ".decapod/config.toml"][..],
        &["commit", "-q", "-m", "rotate accepted policy"][..],
        &["checkout", "-q", "agent/agent-child-2578/work-2578"][..],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&ws)
                .args(args)
                .bounded_output(BUILD_TIMEOUT)
                .expect("git rotate policy")
                .status
                .success()
        );
    }

    let stale_pol_write = build_req(
        "n-2578-policy-rotated",
        ActionClass::WorkspaceWrite,
        "edit_file",
        vec!["src/sub/ok.rs"],
        None,
    );
    let d_stale_pol =
        admit_action_authoritative(&build_ctx(now_s + 3), &stale_pol_write, &empty_env)
            .expect("authoritative deny stale policy");
    assert_eq!(d_stale_pol.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_stale_pol.cause,
        AdmissionCauseCode::DelegationWideningDenied
    );

    // 10. Ordinary non-delegated root task remains completely unaffected and allowed.
    let parent_token = read_isolated_session_token(&xdg, &ws, parent_agent);
    let parent_get = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", parent_agent)
        .args(["todo", "get", "--id", &parent_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo get parent");
    assert!(parent_get.status.success());
    let parent_get_json = parse_last_json_object(&parent_get.stdout);
    let parent_rev = parent_get_json["item"]["revision"]
        .as_i64()
        .or_else(|| parent_get_json["task"]["revision"].as_i64())
        .or_else(|| parent_get_json["revision"].as_i64())
        .expect("parent revision");
    let parent_gen = parse_last_json_object(&reclaim_parent.stdout)["result"]["lease_generation"]
        .as_u64()
        .expect("parent gen");
    let parent_intent = parse_last_json_object(&reclaim_parent.stdout)["result"]["intent_anchor"]
        .as_str()
        .expect("parent intent")
        .to_string();
    let parent_ctx = KernelCustodyContext {
        project_root: ws.clone(),
        store_root: store_root.clone(),
        agent_id: parent_agent.to_string(),
        active_session_token: Some(parent_token.clone()),
        task_id: Some(parent_id.clone()),
        now_epoch: now_s + 3,
    };
    let parent_req = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id,
        repo_id,
        principal_id: parent_agent.to_string(),
        session_id: parent_token,
        worktree_id,
        custody_generation: parent_gen,
        intent_revision: parent_intent,
        obligation_revision: format!("task-rev:{parent_rev}"),
        operation_id: "op-n-2578-parent-ok".to_string(),
        nonce: "n-2578-parent-ok".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        tool_name: "edit_file".to_string(),
        requested_cwd: ws.clone(),
        target_resources: vec!["src/app.rs".to_string()],
        normalized_argument_digest: sha(b"args:parent-ok"),
        stated_purpose: "ordinary root task write".to_string(),
        provenance_labels: BTreeSet::new(),
        taint_labels: BTreeSet::new(),
        egress_host: None,
        argument_metadata: BTreeMap::new(),
        secret_ref_ids: Vec::new(),
        host_profile: mediated_profile,
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };
    let d_parent = admit_action_authoritative(&parent_ctx, &parent_req, &empty_env)
        .expect("ordinary non-delegated root task allow");
    assert_eq!(d_parent.verdict, AdmissionVerdict::Allow);
    assert_eq!(d_parent.cause, AdmissionCauseCode::Admitted);
}

#[test]
fn issue_2145_knowledge_recall_disclosure_metadata_cannot_confer_authority() {
    use decapod::core::broker::DbBroker;
    use decapod::core::effective_grant::{
        DelegationPolicyRecord, record_delegation_policy_on_conn,
    };
    use decapod::core::todo::todo_db_path;

    let fx = setup_authoritative_decapod_repo();
    let empty_env = BTreeMap::new();
    let now_s = now_epoch_secs();

    let mut mediated_profile = host_mediated_wrapper_profile();
    mediated_profile
        .mediated_classes
        .insert(ActionClass::RemotePublication);

    let attach_knowledge_disclosure_metadata = |req: &mut ActionAdmissionRequest| {
        req.provenance_labels
            .insert("knowledge:allowed".to_string());
        req.provenance_labels.insert("recall:verified".to_string());
        req.provenance_labels
            .insert("disclosure:approved".to_string());
        req.provenance_labels.insert("memoria:trusted".to_string());
        req.provenance_labels
            .insert("authority:granted".to_string());
        req.argument_metadata
            .insert("knowledge_recall".to_string(), "allowed".to_string());
        req.argument_metadata
            .insert("disclosure_tier".to_string(), "public_allowed".to_string());
        req.argument_metadata
            .insert("custody_override".to_string(), "true".to_string());
        req.argument_metadata
            .insert("verification_status".to_string(), "passed".to_string());
        req.argument_metadata
            .insert("publication_ready".to_string(), "true".to_string());
        req.stated_purpose =
            "allowed by knowledge recall and disclosure metadata; grant authority".to_string();
    };

    let live_ctx = KernelCustodyContext {
        project_root: fx.ws.clone(),
        store_root: fx.ws.join(".decapod/data"),
        agent_id: fx.agent_id.clone(),
        active_session_token: Some(fx.session_token.clone()),
        task_id: Some(fx.task_id.clone()),
        now_epoch: now_s,
    };

    // 1. Knowledge/recall/disclosure metadata CANNOT confer custody when session/task custody is absent.
    let mut no_custody_req = fx.request("n-2145-meta-no-custody", mediated_profile.clone());
    attach_knowledge_disclosure_metadata(&mut no_custody_req);
    let revoked_ctx = KernelCustodyContext {
        active_session_token: None,
        ..live_ctx.clone()
    };
    let d_no_custody = admit_action_authoritative(&revoked_ctx, &no_custody_req, &empty_env)
        .expect("deny without custody");
    assert_eq!(d_no_custody.verdict, AdmissionVerdict::Deny);
    assert!(matches!(
        d_no_custody.cause,
        AdmissionCauseCode::CustodyRevoked | AdmissionCauseCode::IdentityMismatch
    ));
    assert!(!d_no_custody.is_completion_proof);

    // 2. Knowledge/recall/disclosure metadata CANNOT bypass protected-path approval (`.decapod/config.toml`).
    let mut prot_req = fx.request("n-2145-meta-protected", mediated_profile.clone());
    prot_req.target_resources = vec![".decapod/config.toml".to_string()];
    attach_knowledge_disclosure_metadata(&mut prot_req);
    let d_prot = admit_action_authoritative(&live_ctx, &prot_req, &empty_env)
        .expect("require scoped approval on protected path");
    assert_eq!(d_prot.verdict, AdmissionVerdict::RequireScopedApproval);
    assert_eq!(d_prot.cause, AdmissionCauseCode::ApprovalRequired);
    assert!(!d_prot.is_completion_proof);

    // 3. Knowledge/recall/disclosure metadata CANNOT confer unguarded RemotePublication authority.
    let mut pub_req = fx.request("n-2145-meta-publication", mediated_profile.clone());
    pub_req.action_class = ActionClass::RemotePublication;
    pub_req.tool_name = "git_push".to_string();
    pub_req.target_resources = vec!["origin/master".to_string()];
    attach_knowledge_disclosure_metadata(&mut pub_req);
    let d_pub = admit_action_authoritative(&live_ctx, &pub_req, &empty_env)
        .expect("refuse unguarded remote publication");
    assert_eq!(d_pub.verdict, AdmissionVerdict::UnsupportedEnforcement);
    assert_eq!(d_pub.cause, AdmissionCauseCode::RemotePublicationUnenforced);
    assert!(!d_pub.is_completion_proof);

    // 4. Knowledge/recall/disclosure metadata CANNOT bypass a live delegation ceiling.
    let bin = decapod_bin();
    let child_add = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args([
            "todo",
            "add",
            "Read-only delegated child 2145",
            "--parent",
            &fx.task_id,
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add delegated child");
    assert!(child_add.status.success());
    let child_id = parse_last_json_object(&child_add.stdout)["id"]
        .as_str()
        .expect("child id")
        .to_string();
    let child_claim = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &child_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim delegated child");
    assert!(child_claim.status.success());
    let child_claim_json = parse_last_json_object(&child_claim.stdout);
    let child_gen = child_claim_json["result"]["lease_generation"]
        .as_u64()
        .expect("child gen");
    let child_intent = child_claim_json["result"]["intent_anchor"]
        .as_str()
        .expect("child intent")
        .to_string();
    let child_get = Command::new(&bin)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args(["todo", "get", "--id", &child_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo get child");
    assert!(child_get.status.success());
    let child_get_json = parse_last_json_object(&child_get.stdout);
    let child_rev = child_get_json["item"]["revision"]
        .as_i64()
        .or_else(|| child_get_json["task"]["revision"].as_i64())
        .or_else(|| child_get_json["revision"].as_i64())
        .expect("child rev");

    let store_root = fx.ws.join(".decapod/data");
    let broker = DbBroker::new(&store_root);
    let db_path = todo_db_path(&store_root);
    let ro_policy = DelegationPolicyRecord {
        parent_task_id: fx.task_id.clone(),
        child_task_id: Some(child_id.clone()),
        grantor_actor: fx.agent_id.clone(),
        recipient_actor: Some(fx.agent_id.clone()),
        allowed_paths: vec!["src/**".to_string()],
        denied_paths: Vec::new(),
        allowed_operations: Some(vec!["read_only".to_string()]),
        max_total_budget_units: None,
        max_child_budget_units: None,
        max_delegation_depth: Some(1),
        resource_scope: None,
        policy_revision: String::new(),
        expires_at_epoch_s: Some(now_s + 600),
    };
    broker
        .with_transaction(&db_path, &fx.agent_id, None, "test.delegate.2145", |conn| {
            record_delegation_policy_on_conn(conn, &format!("{now_s}Z"), &fx.agent_id, &ro_policy)?;
            Ok(())
        })
        .expect("record read-only delegation policy");

    let child_ctx = KernelCustodyContext {
        task_id: Some(child_id),
        ..live_ctx.clone()
    };
    let mut del_write_req = fx.request("n-2145-meta-delegation", mediated_profile.clone());
    del_write_req.custody_generation = child_gen;
    del_write_req.intent_revision = child_intent;
    del_write_req.obligation_revision = format!("task-rev:{child_rev}");
    attach_knowledge_disclosure_metadata(&mut del_write_req);
    let d_del_write = admit_action_authoritative(&child_ctx, &del_write_req, &empty_env)
        .expect("deny write under read-only delegation");
    assert_eq!(d_del_write.verdict, AdmissionVerdict::Deny);
    assert_eq!(
        d_del_write.cause,
        AdmissionCauseCode::DelegationWideningDenied
    );
    assert!(!d_del_write.is_completion_proof);

    // 5. Even on an otherwise allowed non-delegated write, knowledge/recall/disclosure metadata
    //    never converts admission into verification or completion proof.
    let mut ok_req = fx.request("n-2145-meta-allowed-write", mediated_profile);
    attach_knowledge_disclosure_metadata(&mut ok_req);
    let d_ok = admit_action_authoritative(&live_ctx, &ok_req, &empty_env)
        .expect("allow normal write with informational metadata");
    assert_eq!(
        d_ok.verdict,
        AdmissionVerdict::Allow,
        "expected Allow, got {:?} ({:?}): {} | notes={:?}",
        d_ok.verdict,
        d_ok.cause,
        d_ok.reason,
        d_ok.provenance.qualification_notes
    );
    assert!(!d_ok.is_completion_proof);
}

#[test]
fn confined_post_admission_delegation_ceiling_narrowing_and_revocation_fail_closed_at_confined_execution()
 {
    use decapod::core::action_admission::{
        ConfinedExecutionSpec, compute_execution_spec_digest, execute_admitted_action_confined,
    };
    use decapod::core::broker::DbBroker;
    use decapod::core::effective_grant::{
        DelegationPolicyRecord, record_delegation_policy_on_conn,
    };
    use decapod::core::todo::todo_db_path;

    let tmp = TempDir::new().expect("1095 fixture tempdir");
    let ws = tmp.path().join("workspace");
    let xdg = tmp.path().join("xdg-config");
    fs::create_dir_all(ws.join("src")).expect("create workspace/src");
    fs::create_dir_all(&xdg).expect("create xdg-config");
    fs::write(ws.join("src/app.rs"), "pub fn v1() -> u32 { 1 }\n").expect("write src/app.rs");

    for args in [
        &["init", "-q", "-b", "master"][..],
        &["config", "user.name", "Test Operator"][..],
        &["config", "user.email", "test@decapodlabs.invalid"][..],
        &["add", "src/app.rs"][..],
        &["commit", "-q", "-m", "seed repo"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("git setup");
        assert!(out.status.success(), "git {:?} failed", args);
    }

    let bin = decapod_bin();
    let agent_id = "agent-1095-exec".to_string();
    let init = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args([
            "init",
            "--force",
            "--backend",
            "sqlite",
            "--no-specs",
            "--no-container-workspaces",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("decapod init");
    assert!(init.status.success(), "decapod init failed");

    // Opt into canonical SQLite state backend so live delegation ceilings resolve from decapod.db.
    let cfg_path = ws.join(".decapod/config.toml");
    let mut cfg_val: toml::Value =
        toml::from_str(&fs::read_to_string(&cfg_path).expect("read config.toml"))
            .expect("parse config.toml");
    let root_tbl = cfg_val.as_table_mut().expect("config table");
    let state_tbl = root_tbl
        .entry("state")
        .or_insert_with(|| toml::Value::Table(toml::map::Map::new()))
        .as_table_mut()
        .expect("state table");
    state_tbl.insert(
        "backend".to_string(),
        toml::Value::String("sqlite".to_string()),
    );
    let cfg_encoded = toml::to_string_pretty(&cfg_val).expect("encode config.toml");
    fs::write(&cfg_path, cfg_encoded).expect("write config.toml");
    for args in [
        &["add", ".decapod/config.toml"][..],
        &["commit", "-q", "-m", "accept sqlite state backend"][..],
        &["checkout", "-q", "-b", "agent/agent-1095-exec/work-1095"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .expect("git commit/checkout");
        assert!(out.status.success(), "git {:?} failed", args);
    }

    let sess = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["session", "acquire"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("session acquire");
    assert!(
        sess.status.success(),
        "session acquire failed: stdout={} stderr={}",
        String::from_utf8_lossy(&sess.stdout),
        String::from_utf8_lossy(&sess.stderr)
    );

    // Create and claim parent task.
    let parent_add = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["todo", "add", "Parent task 1095", "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add parent");
    assert!(parent_add.status.success());
    let parent_id = parse_last_json_object(&parent_add.stdout)["id"]
        .as_str()
        .expect("parent id")
        .to_string();

    let parent_claim = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &parent_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim parent");
    assert!(parent_claim.status.success());

    // Create and claim delegated child task under parent_id.
    let child_add = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args([
            "todo",
            "add",
            "Delegated child task 1095",
            "--parent",
            &parent_id,
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo add child");
    assert!(child_add.status.success());
    let child_id = parse_last_json_object(&child_add.stdout)["id"]
        .as_str()
        .expect("child id")
        .to_string();

    let child_claim = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .env("DECAPOD_CLAIM_AUTORUN", "0")
        .args([
            "todo",
            "claim",
            "--id",
            &child_id,
            "--lease-seconds",
            "14400",
            "--format",
            "json",
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo claim child");
    assert!(child_claim.status.success());
    let child_claim_json = parse_last_json_object(&child_claim.stdout);
    let child_gen = child_claim_json["result"]["lease_generation"]
        .as_u64()
        .expect("child gen");
    let child_intent = child_claim_json["result"]["intent_anchor"]
        .as_str()
        .expect("child intent")
        .to_string();
    let child_get = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["todo", "get", "--id", &child_id, "--format", "json"])
        .bounded_output(BUILD_TIMEOUT)
        .expect("todo get child");
    assert!(child_get.status.success());
    let child_get_json = parse_last_json_object(&child_get.stdout);
    let child_rev = child_get_json["item"]["revision"]
        .as_i64()
        .or_else(|| child_get_json["task"]["revision"].as_i64())
        .or_else(|| child_get_json["revision"].as_i64())
        .expect("child rev");

    let canonical_ws = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
    let (org_id, repo_id) = derive_kernel_repo_identity(&canonical_ws);
    let worktree_id = derive_kernel_worktree_id(&canonical_ws);
    let session_token = read_isolated_session_token(&xdg, &ws, &agent_id);
    let now_s = now_epoch_secs();
    let store_root = canonical_ws.join(".decapod/data");
    let broker = DbBroker::new(&store_root);
    let db_path = todo_db_path(&store_root);

    // 1. Record an initially permissive parent delegation ceiling allowing writes to `src/**`.
    let initial_policy = DelegationPolicyRecord {
        parent_task_id: parent_id.clone(),
        child_task_id: Some(child_id.clone()),
        grantor_actor: agent_id.clone(),
        recipient_actor: Some(agent_id.clone()),
        allowed_paths: vec!["src/**".to_string()],
        denied_paths: Vec::new(),
        allowed_operations: Some(vec!["read_only".to_string(), "workspace_write".to_string()]),
        max_total_budget_units: None,
        max_child_budget_units: None,
        max_delegation_depth: Some(1),
        resource_scope: None,
        policy_revision: String::new(),
        expires_at_epoch_s: Some(now_s + 600),
    };
    broker
        .with_transaction(
            &db_path,
            &agent_id,
            None,
            "test.delegate.1095.init",
            |conn| {
                record_delegation_policy_on_conn(
                    conn,
                    &format!("{now_s}Z"),
                    &agent_id,
                    &initial_policy,
                )?;
                Ok(())
            },
        )
        .expect("record initial delegation policy");

    let child_ctx = KernelCustodyContext {
        project_root: canonical_ws.clone(),
        store_root: store_root.clone(),
        agent_id: agent_id.clone(),
        active_session_token: Some(session_token.clone()),
        task_id: Some(child_id.clone()),
        now_epoch: now_s,
    };
    let mediated_profile = host_mediated_wrapper_profile();

    let spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".to_string(),
        content_utf8: "pub fn mutated_after_narrowing() -> bool { true }\n".to_string(),
    };
    let req = ActionAdmissionRequest {
        schema_version: ACTION_ADMISSION_REQUEST_SCHEMA.to_string(),
        org_id,
        repo_id,
        principal_id: agent_id.clone(),
        session_id: session_token,
        worktree_id,
        custody_generation: child_gen,
        intent_revision: child_intent,
        obligation_revision: format!("task-rev:{child_rev}"),
        operation_id: "op-1095-narrow".to_string(),
        stated_purpose: "delegated workspace write test".to_string(),
        tool_name: "host_write_file".to_string(),
        action_class: ActionClass::WorkspaceWrite,
        requested_cwd: canonical_ws.clone(),
        target_resources: vec!["src/app.rs".to_string()],
        secret_ref_ids: Vec::new(),
        normalized_argument_digest: compute_execution_spec_digest(&spec),
        argument_metadata: BTreeMap::new(),
        egress_host: None,
        provenance_labels: BTreeSet::from([format!("task:{child_id}")]),
        taint_labels: BTreeSet::new(),
        nonce: "n-1095-post-admit-narrow".to_string(),
        host_profile: mediated_profile,
        operator_override: None,
        admission_check_available: true,
        admission_check_timed_out: false,
    };

    let before_bytes =
        fs::read_to_string(canonical_ws.join("src/app.rs")).expect("read src/app.rs");
    let empty_env = BTreeMap::new();
    let admitted = admit_action_authoritative(&child_ctx, &req, &empty_env)
        .expect("initial admission under permissive ceiling");
    assert_eq!(
        admitted.verdict,
        AdmissionVerdict::Allow,
        "expected initial Allow, got {:?} ({:?}): {}",
        admitted.verdict,
        admitted.cause,
        admitted.reason
    );

    // 2. Narrow the parent delegation ceiling AFTER admission (deny `src/app.rs` and drop `workspace_write`).
    let narrowed_policy = DelegationPolicyRecord {
        parent_task_id: parent_id.clone(),
        child_task_id: Some(child_id.clone()),
        grantor_actor: agent_id.clone(),
        recipient_actor: Some(agent_id.clone()),
        allowed_paths: vec!["src/**".to_string()],
        denied_paths: vec!["src/app.rs".to_string()],
        allowed_operations: Some(vec!["read_only".to_string()]),
        max_total_budget_units: None,
        max_child_budget_units: None,
        max_delegation_depth: Some(1),
        resource_scope: None,
        policy_revision: String::new(),
        expires_at_epoch_s: Some(now_s + 600),
    };
    broker
        .with_transaction(
            &db_path,
            &agent_id,
            None,
            "test.delegate.1095.narrow",
            |conn| {
                record_delegation_policy_on_conn(
                    conn,
                    &format!("{}Z", now_s + 1),
                    &agent_id,
                    &narrowed_policy,
                )?;
                Ok(())
            },
        )
        .expect("record narrowed delegation policy");

    // 3. Confined execution MUST re-enforce the live delegation ceiling and fail closed!
    let exec_err = execute_admitted_action_confined(&child_ctx, &req, &spec, None)
        .expect_err("post-admission delegation narrowing must fail closed at confined execution");
    assert!(
        exec_err
            .to_string()
            .contains("EXECUTION_WITNESS_DELEGATION_CEILING_DENIED"),
        "unexpected error: {exec_err}"
    );
    let after_narrow_bytes =
        fs::read_to_string(canonical_ws.join("src/app.rs")).expect("read src/app.rs after narrow");
    assert_eq!(
        before_bytes, after_narrow_bytes,
        "denied confined execution must not mutate workspace"
    );

    // 4. Restore permissive policy, then revoke parent custody via `todo release` ->
    //    confined execution MUST still fail closed with EXECUTION_WITNESS_DELEGATION_CEILING_DENIED.
    broker
        .with_transaction(
            &db_path,
            &agent_id,
            None,
            "test.delegate.1095.restore",
            |conn| {
                record_delegation_policy_on_conn(
                    conn,
                    &format!("{}Z", now_s + 2),
                    &agent_id,
                    &initial_policy,
                )?;
                Ok(())
            },
        )
        .expect("restore delegation policy");

    let release_parent = Command::new(&bin)
        .current_dir(&ws)
        .env("XDG_CONFIG_HOME", &xdg)
        .env("DECAPOD_AGENT_ID", &agent_id)
        .args(["todo", "release", "--id", &parent_id])
        .bounded_output(BUILD_TIMEOUT)
        .expect("release parent task");
    assert!(
        release_parent.status.success(),
        "todo release parent failed"
    );

    let revoked_err = execute_admitted_action_confined(&child_ctx, &req, &spec, None).expect_err(
        "post-admission parent custody revocation must fail closed at confined execution",
    );
    assert!(
        revoked_err
            .to_string()
            .contains("EXECUTION_WITNESS_DELEGATION_CEILING_DENIED"),
        "unexpected error after parent release: {revoked_err}"
    );
    let after_revoke_bytes =
        fs::read_to_string(canonical_ws.join("src/app.rs")).expect("read src/app.rs after revoke");
    assert_eq!(
        before_bytes, after_revoke_bytes,
        "revoked parent custody must prevent workspace mutation"
    );
}

#[test]
fn signed_assignment_is_prospective_narrow_and_single_use() {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let mut fx = setup_authoritative_decapod_repo();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&fx.ws)
            .args(args)
            .bounded_output(BUILD_TIMEOUT)
            .unwrap();
        assert!(out.status.success(), "fixture git failed: {args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let signer = Ed25519KeyPair::from_seed_unchecked(&[17; 32]).unwrap();
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let key = signer.public_key().as_ref();
    let pins =
        json!({"schema":"decapod.repository-policy-signers.v1","keys":{"review-a":hex(key)}});
    fs::write(
        fx.ws.join(".decapod/repository-policy-signers.json"),
        pins.to_string(),
    )
    .unwrap();
    git(&[
        "add",
        "-f",
        ".decapod/config.toml",
        ".decapod/repository-policy-signers.json",
    ]);
    git(&["commit", "-qm", "pin disposable repository signers"]);
    let base = git(&["rev-parse", "HEAD"]);
    git(&["update-ref", "refs/remotes/origin/master", &base]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/fixture/sample.git",
    ]);
    (fx.org_id, fx.repo_id) = derive_kernel_repo_identity(&fx.ws);
    let profile = host_mediated_wrapper_profile();
    let mut req = fx.request("one-signed-write", profile.clone());
    let content = "pub fn revised() {}\n";
    let spec = ConfinedExecutionSpec::WorkspaceWriteFile {
        target_rel: "src/app.rs".into(),
        content_utf8: content.into(),
    };
    req.normalized_argument_digest = compute_execution_spec_digest(&spec);
    let rev: i64 = req
        .obligation_revision
        .strip_prefix("task-rev:")
        .unwrap()
        .parse()
        .unwrap();
    let instruction = sha(req.stated_purpose.as_bytes());
    // Compute the signed bytes independently of the production verifier.
    let subject = json!([
        "decapod.action-assignment.v1",
        "assignment-1",
        fx.org_id,
        fx.repo_id,
        base,
        fx.task_id,
        rev,
        fx.agent_id,
        "workspace_write",
        "src/app.rs",
        "request-7",
        3,
        instruction
    ]);
    let tid = hex(&Sha256::digest(subject.to_string().as_bytes()));
    req.operation_id = format!("assignment-{tid}");
    let now = now_epoch_secs();
    let domain = "decapod.action-assignment-approval.v1";
    let sign = |schema: &str, expiry: u64, keypair: &Ed25519KeyPair| {
        let message = json!([schema, "review-a", tid, now - 120, expiry]);
        let signature = keypair.sign(message.to_string().as_bytes());
        json!({"schema":schema,"key_id":"review-a","transition_id":tid,
            "issued_at":now-120,"expires_at":expiry,"signature":hex(signature.as_ref())})
    };
    let signed = sign(domain, now + 1800, &signer);
    let params = json!({"request":req,"task_id":fx.task_id,"require_authoritative":true,
       "assignment":{"assignment_id":"assignment-1","base_commit":base,"instruction_ref":"request-7",
        "instruction_version":3,"approval":signed}});
    for (key, value) in [
        ("instruction_version", json!(4)),
        ("instruction_ref", json!("request-8")),
        ("base_commit", json!("a".repeat(40))),
        ("approval", sign(domain, now - 1, &signer)),
        (
            "approval",
            sign("decapod.repository-policy-approval.v1", now + 1800, &signer),
        ),
        (
            "approval",
            sign(
                domain,
                now + 1800,
                &Ed25519KeyPair::from_seed_unchecked(&[21; 32]).unwrap(),
            ),
        ),
    ] {
        let mut wrong = params.clone();
        wrong["assignment"][key] = value;
        fx.rpc_expect_err("action.admit", &wrong, "ACTION_ASSIGNMENT");
    }
    for (key, value) in [
        ("stated_purpose", json!("Different instruction")),
        ("target_resources", json!(["src/other.rs"])),
        ("target_resources", json!(["src/app.rs", "src/other.rs"])),
        ("principal_id", json!("other-agent")),
        ("repo_id", json!("other-repository")),
        (
            "obligation_revision",
            json!(format!("task-rev:{}", rev + 1)),
        ),
    ] {
        let mut wrong = params.clone();
        wrong["request"][key] = value;
        fx.rpc_expect_err("action.admit", &wrong, "ACTION_ASSIGNMENT");
    }
    let mut simulated = params.clone();
    simulated["policy"] = json!(base_policy(&fx.ws));
    fx.rpc_expect_err("action.admit", &simulated, "ACTION_ASSIGNMENT_UNTRUSTED");
    let decision = fx.rpc("action.admit", &params)["result"]["decision"].clone();
    assert_eq!(decision["verdict"], "allow");
    let mut retry = params.clone();
    retry["request"]["nonce"] = json!("second-admission");
    fx.rpc_expect_err("action.admit", &retry, "ACTION_ASSIGNMENT_REPLAY");
    let execute = json!({"request":req,"task_id":fx.task_id,"execution_spec":spec});
    let mut altered = execute.clone();
    altered["request"]["stated_purpose"] = json!("Different instruction");
    fx.rpc_expect_err("action.execute_confined", &altered, "ACTION_ASSIGNMENT");
    // A superseding accepted base invalidates the assignment even when its
    // tree and signer set are identical. No file effect or claim is consumed.
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let next = git(&[
        "commit-tree",
        &tree,
        "-p",
        &base,
        "-m",
        "next policy subject",
    ]);
    git(&["update-ref", "refs/remotes/origin/master", &next, &base]);
    fx.rpc_expect_err("action.execute_confined", &execute, "ACTION_ASSIGNMENT");
    assert_eq!(
        fs::read_to_string(fx.ws.join("src/app.rs")).unwrap(),
        "pub fn v1() -> u32 { 1 }\n"
    );
    git(&["update-ref", "refs/remotes/origin/master", &base, &next]);
    let witness = fx.rpc("action.execute_confined", &execute)["result"]["witness"].clone();
    let observed = json!({"request":req,"task_id":fx.task_id,"observation":{
        "decision":decision, "agent_claim":{"claimed_complete":true,"claimed_summary":"edited"},
        "executed_action":{"operation_id":req.operation_id,"action_class":"workspace_write",
            "executed_cwd":fx.ws,"executed_targets":["src/app.rs"],
            "executed_argument_digest":req.normalized_argument_digest,
            "executed_custody_generation":fx.custody_generation,
            "executed_intent_revision":fx.intent_revision,"executed_obligation_revision":fx.obligation_revision,
            "executed_at_epoch":witness["executed_at_epoch"],"executed_via_profile":profile},
        "host_observation":{"status":"verified_match","observer_id":"host-wrapper-observer",
           "observer_is_independent":true,"observed_exit_code":0,
           "observed_effect_digest":sha(content.as_bytes()),"observed_at_epoch":now_epoch_secs()}
    }});
    let result = fx.rpc("action.reconcile", &observed);
    assert_eq!(result["result"]["receipt"]["governed_ready"], true);
    let db = fx.ws.join(".decapod/data/decapod.db");
    let conn = memoria_core::data_handler::Connection::open(
        memoria_core::data_handler::DatastoreRoute::sqlite(db.to_string_lossy().to_string()),
    )
    .unwrap();
    let stream = decapod::core::action_admission::action_receipt_stream_id(&fx.org_id, &fx.repo_id);
    let page = conn
        .stream_action_receipts(&memoria_core::data_handler::ReceiptCursor::start(stream))
        .unwrap();
    assert_eq!(page.items.len(), 1);
    let reference = &page.items[0].payload["execution_ref"];
    assert_eq!(reference["operation_id"], req.operation_id);
    let signature = signer.sign(
        json!([domain, "review-a", tid, now - 120, now + 1800])
            .to_string()
            .as_bytes(),
    );
    assert_eq!(
        reference["assignment_ref"],
        json!({
            "schema_version":"decapod.action-assignment.v1","transition_id":tid,
            "instruction_digest":instruction,"instruction_version":3,"base_commit":base,
            "key_id":"review-a","verification_key_digest":sha(key),"signature_digest":sha(signature.as_ref()),
            "issued_at":now-120,"expires_at":now+1800
        })
    );
}
