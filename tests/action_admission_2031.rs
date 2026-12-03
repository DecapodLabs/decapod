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
    AdmissionCauseCode, AdmissionVerdict, AgentCompletionClaim, BoundaryPolicy, DelegationCeiling,
    EnforcementMode, ExecutedActionSnapshot, HostEnforcementProfile, HostObservedEffect,
    NonceReplayLedger, ObservedEffectStatus, OciBoundaryEvidence, OperatorOverride,
    ReconciliationStatus, admit_action, default_host_enforcement_matrix,
    derive_kernel_repo_identity, derive_kernel_worktree_id, reconcile_action_effect,
    verify_oci_boundary_evidence,
};
use decapod::core::bounded_process::{BUILD_TIMEOUT, BoundedCommand};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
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
        .args(["init", "--force", "--no-specs", "--no-container-workspaces"])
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
    fn rpc(&self, op: &str, params: &Value) -> Value {
        let bin = decapod_bin();
        let params_str = serde_json::to_string(params).expect("serialize rpc params");
        let out = Command::new(&bin)
            .current_dir(&self.ws)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("DECAPOD_AGENT_ID", &self.agent_id)
            .args(["rpc", "--op", op, "--params", &params_str])
            .bounded_output(BUILD_TIMEOUT)
            .unwrap_or_else(|e| panic!("rpc {op} failed to spawn: {e}"));
        assert!(
            out.status.success(),
            "rpc {op} exited non-zero: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        parse_last_json_object(&out.stdout)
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
        .args(["init", "--force", "--no-specs", "--no-container-workspaces"])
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

    // Legitimate new custody generation obtains a valid fresh admission, executes real write,
    // reconciles cleanly via independent kernel readback, and blocks second reconciliation replay!
    fx.custody_generation = new_gen;
    fx.obligation_revision = format!("task-rev:{new_rev}");
    let req2 = fx.request("durable-nonce-gen2-ok", profile.clone());
    let admit2 = fx.rpc(
        "action.admit",
        &json!({
            "request": req2,
            "task_id": fx.task_id,
            "require_authoritative": true,
        }),
    );
    assert_eq!(admit2["result"]["decision"]["verdict"], json!("allow"));

    let v3_bytes = b"pub fn v3_governed() -> u32 { 3 }\n";
    fs::write(fx.ws.join("src/app.rs"), v3_bytes).expect("write v3");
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
                "observed_effect_digest": sha(v3_bytes),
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

    // Positive before-effect test: valid mediated write executes confined to workspace and reconciles.
    let valid_req = fx.request("wrapper-valid-write", host_profile.clone());
    let valid_params_file = fx._tmp.path().join("valid_params.json");
    fs::write(
        &valid_params_file,
        serde_json::to_string(&json!({"request": valid_req, "task_id": fx.task_id})).unwrap(),
    )
    .unwrap();
    let wrapper_payload = "pub fn v2_host_wrapper() -> u32 { 2 }\n";
    let valid_run = Command::new(&wrapper_path)
        .current_dir(&fx.ws)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("DECAPOD_AGENT_ID", &fx.agent_id)
        .args([
            bin.to_str().unwrap(),
            valid_params_file.to_str().unwrap(),
            fx.ws.join("src/app.rs").to_str().unwrap(),
            wrapper_payload,
        ])
        .bounded_output(BUILD_TIMEOUT)
        .expect("run wrapper valid");
    assert!(
        valid_run.status.success(),
        "wrapper valid failed: stdout={} stderr={}",
        String::from_utf8_lossy(&valid_run.stdout),
        String::from_utf8_lossy(&valid_run.stderr)
    );
    let admit_json = parse_last_json_object(&valid_run.stdout);
    let actual_disk_bytes = fs::read(fx.ws.join("src/app.rs")).expect("host readback");
    assert_eq!(actual_disk_bytes, wrapper_payload.as_bytes());
    let rec_wrapper = fx.rpc(
        "action.reconcile",
        &json!({
            "request": valid_req,
            "task_id": fx.task_id,
            "observation": {
                "decision": admit_json["result"]["decision"],
                "agent_claim": {"claimed_complete": true, "claimed_summary": "wrapper wrote v2"},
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
                    "observer_id": "host-mediated-wrapper",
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
        let oci_req = fx.request("oci-real-container-write", oci_profile.clone());
        let oci_admit = fx.rpc(
            "action.admit",
            &json!({
                "request": oci_req,
                "task_id": fx.task_id,
                "require_authoritative": true,
            }),
        );
        assert_eq!(oci_admit["result"]["decision"]["verdict"], json!("allow"));

        // Claiming oci_container_mediated_wrapper WITHOUT oci_boundary_evidence MUST fail closed.
        let missing_oci_ev = fx.rpc(
            "action.reconcile",
            &json!({
                "request": oci_req,
                "task_id": fx.task_id,
                "observation": {
                    "decision": oci_admit["result"]["decision"],
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "claimed oci without evidence"},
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
                        "observer_id": "oci-host-wrapper",
                        "observer_is_independent": true,
                        "observed_exit_code": 0,
                        "observed_effect_digest": sha(&actual_disk_bytes),
                        "observed_at_epoch": now_epoch_secs()
                    }
                }
            }),
        );
        assert_eq!(
            missing_oci_ev["result"]["receipt"]["governed_ready"],
            json!(false)
        );

        // Execute REAL confined OCI container mounting ONLY canonical workspace at /workspace:rw.
        // Prove physically inside container that outside-host path does not exist, then write /workspace/src/app.rs.
        let cid_file = fx._tmp.path().join("oci.cid");
        let mount_spec = format!("{}:/workspace:rw", fx.ws.display());
        let outside_probe = fx.outside.join("host_secret.txt");
        let container_script = format!(
            "set -eu; test ! -e '{}'; printf 'pub fn v3_oci_isolated() -> u32 {{ 3 }}\\n' > /workspace/src/app.rs",
            outside_probe.display()
        );
        let oci_run = Command::new(&runtime)
            .args([
                "run",
                "--cidfile",
                cid_file.to_str().unwrap(),
                "--network=none",
                "--cap-drop=ALL",
                "--workdir",
                "/workspace",
                "-v",
                &mount_spec,
                &image,
                "/bin/sh",
                "-c",
                &container_script,
            ])
            .bounded_output(BUILD_TIMEOUT)
            .expect("launch real OCI container");
        let container_id = fs::read_to_string(&cid_file)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !container_id.is_empty() {
            let _ = Command::new(&runtime)
                .args(["rm", "-f", &container_id])
                .bounded_output(BUILD_TIMEOUT);
        }
        assert!(
            oci_run.status.success(),
            "real OCI container execution failed ({runtime} {image}): stdout={} stderr={}",
            String::from_utf8_lossy(&oci_run.stdout),
            String::from_utf8_lossy(&oci_run.stderr)
        );
        assert!(
            container_id.len() >= 12,
            "expected genuine OCI container ID from --cidfile, got '{container_id}'"
        );
        let oci_disk_bytes = fs::read(fx.ws.join("src/app.rs")).expect("host readback after OCI");
        assert_eq!(oci_disk_bytes, b"pub fn v3_oci_isolated() -> u32 { 3 }\n");
        assert_eq!(
            fs::read_to_string(&outside_probe).unwrap(),
            "host-only-data\n"
        );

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
                    "agent_claim": {"claimed_complete": true, "claimed_summary": "wrote v3 inside OCI container"},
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
                        "observer_id": "oci-host-wrapper",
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
