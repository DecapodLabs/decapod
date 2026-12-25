//! Comprehensive unit & end-to-end integration tests for #2483:
//! - Enterprise workforce & non-human agent authentication (`decapod auth`)
//! - Read-only effective runtime configuration (`decapod config effective`)
//! - Read-only session-free RPCs (`auth.status`, `auth.whoami`, `config.effective`)
//! - Fail-closed negative controls: static-key refusal, revoked/expired delegator
//!   epochs, zero plaintext token/secret leakage, 0600 outside-repo custody,
//!   offline local-first zero-egress preservation, and physical zero-write invariance.

use decapod::core::enterprise_auth::{
    AUTH_SESSION_SCHEMA_VERSION, AssuranceLevel, AuthCredentialType, AuthFlowMode, AuthLoginInput,
    AuthStepUpInput, BackendMode, DeliveryPolicyMode, EFFECTIVE_CONFIG_SCHEMA_VERSION,
    ENTERPRISE_AUTH_NOW_EPOCH_ENV, ENTERPRISE_AUTH_ORIGIN_ENV, ENTERPRISE_AUTH_SESSION_DIR_ENV,
    ERR_AAL2_REQUIRED, ERR_DELEGATING_HUMAN_REQUIRED, ERR_EFFECTIVE_CONFIG_SECRET_LEAK,
    ERR_PRINCIPAL_REVOKED, ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED,
    ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING, ERR_REVOCATION_SUBJECT_COVERAGE_MISSING,
    ERR_REVOCATION_UNAVAILABLE, ERR_SCOPE_MISMATCH, ERR_SESSION_EXPIRED,
    ERR_SESSION_INSECURE_PERMISSIONS, ERR_SESSION_PATH_FORBIDDEN, ERR_SESSION_SYMLINK_REJECTED,
    ERR_STATIC_KEY_FORBIDDEN, EffectiveConfigQuery, EnterpriseSessionStore,
    PRINCIPAL_SCHEMA_VERSION, PrincipalKind, PrincipalRole, RemoteEffectivePolicySnapshot,
    RemoteObservationStatus, RevocationFeed, SECRET_REF_SCHEMA_VERSION, SecretRefV1, auth_login,
    auth_logout, auth_status, auth_step_up, auth_verify_revocation, auth_whoami,
    parse_remote_policy_snapshot, require_aal2, resolve_effective_config,
};
use decapod::core::interop;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tempfile::TempDir;

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn write_local_config(repo_root: &Path, backend: &str, extra_toml: &str) {
    let decapod_dir = repo_root.join(".decapod");
    fs::create_dir_all(&decapod_dir).expect("create .decapod dir");
    let config = format!(
        r#"schema_version = "1.0.0"

[init]
specs = true
ci = false
diagram_style = "mermaid"
entrypoints = ["AGENTS.md"]

[repo]
product_name = "sample-repo"
product_summary = "Vendor-neutral sample repository"
architecture_direction = "cli"
product_type = "service_or_library"
done_criteria = "Tests pass"
base_branch = "main"
primary_languages = ["Rust"]
detected_surfaces = ["cargo"]
external_tracker = false
container_workspaces = false
backend = "{backend}"
declared_capabilities = ["authentication", "control-plane"]

[governance]
protected_paths = [".github/workflows"]
approval_categories = ["destructive_operations"]
{extra_toml}
"#
    );
    fs::write(decapod_dir.join("config.toml"), config).expect("write config.toml");
}

fn init_git_repo_with_remote(dir: &Path, remote_url: Option<&str>) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.name", "Auth Tester"][..],
        &["config", "user.email", "tester@example.invalid"][..],
    ] {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {:?} failed", args);
    }
    if let Some(url) = remote_url {
        let out = Command::new("git")
            .args(["remote", "add", "origin", url])
            .current_dir(dir)
            .output()
            .expect("add remote");
        assert!(out.status.success(), "git remote add failed");
    }
}

fn run_cli(
    repo: &Path,
    auth_dir: &Path,
    args: &[&str],
    stdin_payload: Option<&str>,
    extra_env: &[(&str, &str)],
) -> Output {
    let mut cmd = Command::new(decapod_bin());
    cmd.current_dir(repo)
        .args(args)
        .env(ENTERPRISE_AUTH_SESSION_DIR_ENV, auth_dir)
        .env_remove("DECAPOD_SESSION_PASSWORD")
        .env_remove("DECAPOD_AGENT_ID")
        .env_remove(ENTERPRISE_AUTH_NOW_EPOCH_ENV)
        .env_remove(ENTERPRISE_AUTH_ORIGIN_ENV)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    if stdin_payload.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    let mut child = cmd.spawn().expect("spawn decapod");
    if let Some(payload) = stdin_payload
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(payload.as_bytes())
            .expect("write stdin payload");
    }
    child.wait_with_output().expect("wait for decapod")
}

/// Recursive directory tree digest capturing paths, file types, lengths, and content hashes.
fn snapshot_tree(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        out.insert("<ABSENT>".to_string(), "absent".to_string());
        return out;
    }
    for entry in walkdir::WalkDir::new(root).sort_by_file_name() {
        let entry = entry.expect("walkdir entry");
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if rel.is_empty() {
            continue;
        }
        let meta = fs::symlink_metadata(entry.path()).expect("symlink_metadata");
        if meta.is_dir() {
            out.insert(rel, "dir".to_string());
        } else if meta.is_file() {
            let bytes = fs::read(entry.path()).expect("read file");
            let digest = format!("{:x}", Sha256::digest(&bytes));
            out.insert(rel, format!("file:{}:{digest}", bytes.len()));
        } else {
            out.insert(rel, "other".to_string());
        }
    }
    out
}

#[test]
fn non_human_static_api_keys_and_long_ttls_are_strictly_forbidden() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    write_local_config(repo.path(), "local", "");

    // 1. Explicit --credential-type static-api-key rejected with AUTH_STATIC_KEY_FORBIDDEN.
    let out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--subject",
            "spiffe://example.org/ns/ci/sa/agent",
            "--delegating-human",
            "alice@example.org",
            "--credential-type",
            "static-api-key",
            "--format",
            "json",
        ],
        None,
        &[],
    );
    assert!(!out.status.success(), "static API key must fail closed");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(ERR_STATIC_KEY_FORBIDDEN),
        "expected {ERR_STATIC_KEY_FORBIDDEN}, got: {stderr}"
    );

    // 2. Stdin static API key formats (sk-..., ghp_..., pat_...) rejected.
    for static_canary in [
        "sk-live-canary-9988776655",
        "ghp_canaryStaticToken1234567890",
        "pat_long_lived_static_secret",
        r#"{"sub":"agent-1","zero_static_keys":false,"token":"ephemeral_tok"}"#,
        r#"{"sub":"agent-1","credential_type":"static_api_key","token":"ephemeral_tok"}"#,
        r#"{"sub":"agent-1","api_key":"secret_val"}"#,
    ] {
        let out = run_cli(
            repo.path(),
            custody.path(),
            &[
                "auth",
                "login",
                "--idp",
                "spiffe",
                "--mode",
                "workload",
                "--principal-kind",
                "non-human-agent",
                "--subject",
                "spiffe://example.org/ns/ci/sa/agent",
                "--delegating-human",
                "alice@example.org",
                "--assertion-stdin",
                "--format",
                "json",
            ],
            Some(static_canary),
            &[],
        );
        assert!(
            !out.status.success(),
            "static canary must be rejected: {static_canary}"
        );
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains(ERR_STATIC_KEY_FORBIDDEN),
            "expected {ERR_STATIC_KEY_FORBIDDEN} for `{static_canary}`, got: {combined}"
        );
        // Plaintext secret canary must never be echoed in error diagnostics!
        assert!(
            !combined.contains("sk-live-canary-9988776655")
                && !combined.contains("ghp_canaryStaticToken1234567890")
                && !combined.contains("pat_long_lived_static_secret"),
            "error output leaked static secret canary: {combined}"
        );
    }

    // 3. Long-lived non-human TTL (> 8h) rejected with AUTH_STATIC_KEY_FORBIDDEN.
    let out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "spiffe",
            "--mode",
            "workload",
            "--principal-kind",
            "workload",
            "--subject",
            "spiffe://example.org/ns/prod/sa/runner",
            "--ttl-seconds",
            "86400",
            "--format",
            "json",
        ],
        None,
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(ERR_STATIC_KEY_FORBIDDEN),
        "oversized non-human TTL must fail with {ERR_STATIC_KEY_FORBIDDEN}"
    );

    // 4. NonHumanAgent without --delegating-human fails closed with AUTH_DELEGATING_HUMAN_REQUIRED.
    let out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "spiffe",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--subject",
            "spiffe://example.org/ns/ci/sa/agent",
            "--ttl-seconds",
            "1800",
            "--format",
            "json",
        ],
        None,
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(ERR_DELEGATING_HUMAN_REQUIRED),
        "non-human-agent without delegating_human must fail with {ERR_DELEGATING_HUMAN_REQUIRED}"
    );
}

#[test]
fn non_human_dpop_workload_session_enforces_0600_outside_repo_and_zero_token_leakage() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    init_git_repo_with_remote(repo.path(), Some("https://github.com/acme/widget.git"));
    write_local_config(repo.path(), "local", "");

    let access_canary = "ephemeral_oidc_workload_access_canary_772199";
    let refresh_canary = "ephemeral_oidc_workload_refresh_canary_441822";
    let assertion_json = serde_json::json!({
        "sub": "spiffe://acme.example/ns/ci/sa/agent-2483",
        "delegating_human": "alex@acme.example",
        "access_token": access_canary,
        "refresh_token": refresh_canary,
    })
    .to_string();

    let repo_before = snapshot_tree(repo.path());

    // Login as short-lived non-human agent with SPIFFE + Ed25519 DPoP binding.
    let login_out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "spiffe",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--role",
            "contributor",
            "--org-scope",
            "acme",
            "--repo-scope",
            "acme/widget",
            "--ttl-seconds",
            "1800",
            "--revocation-epoch",
            "3",
            "--delegator-revocation-epoch",
            "7",
            "--assertion-stdin",
            "--format",
            "json",
        ],
        Some(&assertion_json),
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(
        login_out.status.success(),
        "workload login failed: {}",
        String::from_utf8_lossy(&login_out.stderr)
    );
    let login_stdout = String::from_utf8_lossy(&login_out.stdout);
    let login_stderr = String::from_utf8_lossy(&login_out.stderr);
    assert!(
        !login_stdout.contains(access_canary)
            && !login_stdout.contains(refresh_canary)
            && !login_stderr.contains(access_canary)
            && !login_stderr.contains(refresh_canary),
        "plaintext tokens must NEVER appear in login stdout/stderr"
    );

    let login_json: Value = serde_json::from_str(&login_stdout).expect("parse login JSON");
    assert_eq!(login_json["schema"], AUTH_SESSION_SCHEMA_VERSION);
    assert_eq!(login_json["authenticated"], true);
    assert_eq!(login_json["zero_static_keys"], true);
    assert_eq!(login_json["dpop_bound"], true);
    assert!(
        login_json["dpop_jkt"]
            .as_str()
            .is_some_and(|s| s.len() >= 32),
        "expected RFC 7638 DPoP thumbprint"
    );
    assert_eq!(login_json["session_store"]["outside_repository"], true);
    assert_eq!(login_json["principal"]["schema"], PRINCIPAL_SCHEMA_VERSION);
    assert_eq!(login_json["principal"]["kind"], "non_human_agent");
    assert_eq!(
        login_json["principal"]["subject_id"],
        "spiffe://acme.example/ns/ci/sa/agent-2483"
    );
    assert_eq!(
        login_json["principal"]["delegating_human"],
        "alex@acme.example"
    );
    assert_eq!(login_json["principal"]["revocation_epoch"], 3);
    assert_eq!(login_json["principal"]["delegator_revocation_epoch"], 7);

    // Repository directory remained 100% untouched (zero credentials stored inside repo!).
    assert_eq!(
        snapshot_tree(repo.path()),
        repo_before,
        "enterprise auth login must never write files inside repository tree"
    );

    // Verify Unix 0600 permissions on persisted session file AND DPoP key file outside repo.
    #[cfg(unix)]
    {
        let mut found_session = false;
        let mut found_dpop_key = false;
        for entry in walkdir::WalkDir::new(custody.path()) {
            let entry = entry.expect("walk custody");
            let name = entry.file_name().to_string_lossy();
            if name.ends_with(".auth-session.json") {
                found_session = true;
                let mode = fs::metadata(entry.path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "session file must be 0600, got {mode:04o}");
            } else if name.ends_with(".pkcs8.json") {
                found_dpop_key = true;
                let mode = fs::metadata(entry.path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "DPoP key file must be 0600, got {mode:04o}");
            }
        }
        assert!(found_session, "expected outside-repo session file");
        assert!(found_dpop_key, "expected outside-repo DPoP key file");
    }

    // Verify status, whoami, and RPC surfaces emit zero plaintext tokens or secrets.
    for (args, expected_schema) in [
        (
            &["auth", "status", "--format", "json"][..],
            AUTH_SESSION_SCHEMA_VERSION,
        ),
        (
            &["auth", "whoami", "--format", "json"][..],
            PRINCIPAL_SCHEMA_VERSION,
        ),
        (&["auth", "status"][..], "Decapod Auth Status"),
        (&["auth", "whoami"][..], "Decapod Principal"),
    ] {
        let out = run_cli(
            repo.path(),
            custody.path(),
            args,
            None,
            &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
        );
        assert!(out.status.success(), "cmd {:?} failed", args);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stdout.contains(expected_schema));
        assert!(
            !stdout.contains(access_canary)
                && !stdout.contains(refresh_canary)
                && !stderr.contains(access_canary)
                && !stderr.contains(refresh_canary),
            "cmd {:?} leaked plaintext token material",
            args
        );
    }

    // Verify Debug formatting of StoredAuthSession also redacts tokens.
    let store =
        EnterpriseSessionStore::with_root_dir(repo.path(), "local", "acme/widget", custody.path())
            .expect("store");
    let loaded = store.load_readonly().expect("load").expect("session");
    let debug_text = format!("{loaded:?}");
    assert!(
        !debug_text.contains(access_canary) && !debug_text.contains(refresh_canary),
        "Debug formatting leaked tokens: {debug_text}"
    );
    assert!(debug_text.contains("[REDACTED]"));
}

#[test]
fn step_up_aal2_state_machine_and_expiry_fail_closed() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    write_local_config(repo.path(), "local", "");

    // Workforce human PKCE login starts at AAL1.
    let out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "okta",
            "--mode",
            "pkce",
            "--subject",
            "human-operator@acme.example",
            "--role",
            "admin",
            "--aal",
            "aal1",
            "--ttl-seconds",
            "3600",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(out.status.success());

    // Direct require_aal2 check fails closed at AAL1.
    let canonical_repo = repo
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let store = EnterpriseSessionStore::with_root_dir(
        repo.path(),
        "local",
        &canonical_repo,
        custody.path(),
    )
    .unwrap();
    let sess = store.load_readonly().unwrap().unwrap();
    let err = require_aal2(&sess, 1700000010).unwrap_err().to_string();
    assert!(err.contains(ERR_AAL2_REQUIRED), "got: {err}");

    // Step up to AAL2 for 600s via stdin assertion (canary must never leak!).
    let stepup_canary = "webauthn_assertion_secret_canary_991144";
    let step_out = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "step-up",
            "--method",
            "webauthn",
            "--challenge-id",
            "chal_2483_test",
            "--ttl-seconds",
            "600",
            "--assertion-stdin",
            "--format",
            "json",
        ],
        Some(stepup_canary),
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(
        step_out.status.success(),
        "step-up failed: {}",
        String::from_utf8_lossy(&step_out.stderr)
    );
    let step_stdout = String::from_utf8_lossy(&step_out.stdout);
    assert!(
        !step_stdout.contains(stepup_canary),
        "step-up assertion leaked!"
    );
    let step_json: Value = serde_json::from_str(&step_stdout).unwrap();
    assert_eq!(step_json["previous_aal"], "aal1");
    assert_eq!(step_json["current_aal"], "aal2");
    assert_eq!(step_json["step_up_verified"], true);

    // Active during AAL2 window (t = 1700000400 < 1700000700).
    let sess_aal2 = store.load_readonly().unwrap().unwrap();
    assert!(require_aal2(&sess_aal2, 1700000400).is_ok());

    // After AAL2 window expires (t = 1700000800), effective AAL downgrades back to AAL1.
    let err_after = require_aal2(&sess_aal2, 1700000800)
        .unwrap_err()
        .to_string();
    assert!(
        err_after.contains(ERR_AAL2_REQUIRED),
        "expected downgrade: {err_after}"
    );

    let status_after = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "status", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000800")],
    );
    assert!(status_after.status.success());
    let st_json: Value = serde_json::from_slice(&status_after.stdout).unwrap();
    assert_eq!(st_json["aal"], "aal1");
    assert_eq!(st_json["step_up_active"], false);
}

#[test]
fn delegator_revocation_epoch_and_expiry_fail_closed_and_invalidate_custody() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    init_git_repo_with_remote(repo.path(), Some("https://github.com/acme/core.git"));
    write_local_config(repo.path(), "local", "");

    // 1. Login non-human agent delegated by alice@acme.example at delegator_epoch = 4.
    let login = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--subject",
            "agent:ci-bot-1",
            "--delegating-human",
            "alice@acme.example",
            "--ttl-seconds",
            "1800",
            "--revocation-epoch",
            "2",
            "--delegator-revocation-epoch",
            "4",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(login.status.success());

    // 2. Same epoch verifies valid.
    let ok_rev = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "verify-revocation",
            "--principal-epoch",
            "2",
            "--delegator-epoch",
            "4",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(ok_rev.status.success());
    let ok_json: Value = serde_json::from_slice(&ok_rev.stdout).unwrap();
    assert_eq!(ok_json["verified_valid"], true);
    assert_eq!(ok_json["revocation_status"], "valid");

    // 3. Offline revocation check on active session fails closed (AUTH_REVOCATION_UNAVAILABLE).
    let offline_rev = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "verify-revocation", "--offline", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(!offline_rev.status.success());
    assert!(String::from_utf8_lossy(&offline_rev.stderr).contains(ERR_REVOCATION_UNAVAILABLE));

    // 4. Delegating human SCIM revocation epoch advances (4 -> 5) via epoch file -> AUTH_PRINCIPAL_REVOKED!
    let epoch_file = TempDir::new().unwrap();
    let feed_path = epoch_file.path().join("revocation.json");
    fs::write(
        &feed_path,
        serde_json::json!({
            "principal_epochs": { "agent:ci-bot-1": 2 },
            "delegator_epochs": { "alice@acme.example": 5 },
            "revoked_subjects": []
        })
        .to_string(),
    )
    .unwrap();

    let revoked = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "verify-revocation",
            "--epoch-file",
            feed_path.to_str().unwrap(),
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(
        !revoked.status.success(),
        "advanced delegator epoch must fail closed"
    );
    assert!(
        String::from_utf8_lossy(&revoked.stderr).contains(ERR_PRINCIPAL_REVOKED),
        "expected {ERR_PRINCIPAL_REVOKED}, got: {}",
        String::from_utf8_lossy(&revoked.stderr)
    );

    // Local custody MUST have been immediately invalidated!
    let after_whoami = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "whoami", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(after_whoami.status.success());
    let whoami_json: Value = serde_json::from_slice(&after_whoami.stdout).unwrap();
    assert_eq!(whoami_json["authenticated"], false);

    // 5. Expired session fails closed in whoami and status.
    let login2 = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "device",
            "--subject",
            "bob@acme.example",
            "--ttl-seconds",
            "300",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(login2.status.success());

    let expired_status = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "status", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000500")],
    );
    assert!(expired_status.status.success());
    let es_json: Value = serde_json::from_slice(&expired_status.stdout).unwrap();
    assert_eq!(es_json["authenticated"], false);
    assert_eq!(es_json["state"], "expired");
    assert_eq!(es_json["reason_code"], ERR_SESSION_EXPIRED);

    let expired_whoami = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "whoami", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000500")],
    );
    assert!(!expired_whoami.status.success());
    assert!(String::from_utf8_lossy(&expired_whoami.stderr).contains(ERR_SESSION_EXPIRED));

    // Logout removes remaining expired custody cleanly and is idempotent.
    let logout1 = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "logout", "--format", "json"],
        None,
        &[],
    );
    assert!(logout1.status.success());
    let lo1: Value = serde_json::from_slice(&logout1.stdout).unwrap();
    assert_eq!(lo1["logged_out"], true);
    assert_eq!(lo1["session_removed"], true);

    let logout2 = run_cli(
        repo.path(),
        custody.path(),
        &["auth", "logout", "--format", "json"],
        None,
        &[],
    );
    assert!(logout2.status.success());
    let lo2: Value = serde_json::from_slice(&logout2.stdout).unwrap();
    assert_eq!(lo2["session_removed"], false);
}

#[test]
fn custody_rejects_in_repo_paths_wide_permissions_symlinks_and_scope_mismatch() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    write_local_config(repo.path(), "local", "");

    // 1. Inside-repository session path is strictly forbidden.
    let in_repo_dir = repo.path().join(".decapod/bad-auth");
    let err = EnterpriseSessionStore::with_root_dir(repo.path(), "local", "org/repo", &in_repo_dir)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains(ERR_SESSION_PATH_FORBIDDEN),
        "in-repo session dir must fail with {ERR_SESSION_PATH_FORBIDDEN}, got: {err}"
    );

    let cli_in_repo = run_cli(
        repo.path(),
        &in_repo_dir,
        &["auth", "status", "--format", "json"],
        None,
        &[],
    );
    assert!(!cli_in_repo.status.success());
    assert!(String::from_utf8_lossy(&cli_in_repo.stderr).contains(ERR_SESSION_PATH_FORBIDDEN));

    // 2. Scope mismatch rejected when a session file from repo A is transplanted to repo B.
    let store_a = EnterpriseSessionStore::with_root_dir(
        repo.path(),
        "https://idp-a.example",
        "acme/repo-a",
        custody.path(),
    )
    .unwrap();
    let store_b = EnterpriseSessionStore::with_root_dir(
        repo.path(),
        "https://idp-b.example",
        "acme/repo-b",
        custody.path(),
    )
    .unwrap();

    // Seed session for repo A through CLI using origin override.
    let login_a = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "pkce",
            "--subject",
            "alice@acme.example",
            "--origin",
            "https://idp-a.example",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_ORIGIN_ENV, "https://idp-a.example")],
    );
    assert!(login_a.status.success());
    let actual_session_file = fs::read_dir(custody.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.to_string_lossy().ends_with(".auth-session.json"))
        .expect("written session file");

    // Copy session file to store_b's path with 0600 permissions -> must fail with AUTH_SCOPE_MISMATCH!
    fs::copy(&actual_session_file, store_b.file_path()).unwrap();
    #[cfg(unix)]
    fs::set_permissions(store_b.file_path(), fs::Permissions::from_mode(0o600)).unwrap();
    let scope_err = store_b.load_readonly().unwrap_err().to_string();
    assert!(
        scope_err.contains(ERR_SCOPE_MISMATCH),
        "expected {ERR_SCOPE_MISMATCH}, got: {scope_err}"
    );

    // 3. Wide permissions (0644) fail closed with AUTH_SESSION_INSECURE_PERMISSIONS.
    #[cfg(unix)]
    {
        fs::set_permissions(store_b.file_path(), fs::Permissions::from_mode(0o644)).unwrap();
        let perm_err = store_b.load_readonly().unwrap_err().to_string();
        assert!(
            perm_err.contains(ERR_SESSION_INSECURE_PERMISSIONS),
            "expected {ERR_SESSION_INSECURE_PERMISSIONS}, got: {perm_err}"
        );
        let _ = fs::remove_file(store_b.file_path());

        // 4. Symlink at session path fails closed with AUTH_SESSION_SYMLINK_REJECTED.
        symlink(&actual_session_file, store_a.file_path()).unwrap();
        let sym_err = store_a.load_readonly().unwrap_err().to_string();
        assert!(
            sym_err.contains(ERR_SESSION_SYMLINK_REJECTED),
            "expected {ERR_SESSION_SYMLINK_REJECTED}, got: {sym_err}"
        );
    }
}

#[test]
fn effective_config_merges_local_and_remote_read_only_and_rejects_secret_leaks() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    init_git_repo_with_remote(repo.path(), Some("https://github.com/acme/service.git"));
    write_local_config(
        repo.path(),
        "local",
        r#"standing_pr_merge = true

[security]
enforcement_profile = "host_mediated"
allowed_egress_hosts = ["api.example.org"]
"#,
    );

    // 1. Offline local-first mode: unobserved remote status, zero network egress, read_only=true.
    let local_out = run_cli(
        repo.path(),
        custody.path(),
        &["config", "effective", "--format", "json"],
        None,
        &[],
    );
    assert!(
        local_out.status.success(),
        "config effective failed: {}",
        String::from_utf8_lossy(&local_out.stderr)
    );
    let local_json: Value = serde_json::from_slice(&local_out.stdout).unwrap();
    assert_eq!(local_json["schema"], EFFECTIVE_CONFIG_SCHEMA_VERSION);
    assert_eq!(local_json["read_only"], true);
    assert_eq!(local_json["mutations_supported"], false);
    assert_eq!(
        local_json["admin_boundary"]["cli_admin_mutations_allowed"],
        false
    );
    assert_eq!(local_json["backend"]["mode"], "local");
    assert_eq!(local_json["backend"]["offline_local_first"], true);
    assert_eq!(local_json["backend"]["network_egress_performed"], false);
    assert_eq!(local_json["backend"]["remote_policy_status"], "unobserved");
    assert_eq!(
        local_json["delivery_policy"]["mode"],
        "autonomous_hook_delivery"
    );
    assert_eq!(
        local_json["delivery_policy"]["security_enforcement_profile"],
        "host_mediated"
    );
    assert_eq!(
        local_json["delivery_policy"]["require_causal_witness"],
        true
    );
    assert_eq!(local_json["data_governance"]["egress_default_deny"], true);
    assert_eq!(
        local_json["data_governance"]["zero_static_non_human_keys"],
        true
    );

    // 2. Remote backend unauthenticated -> fail-closed observe_only + unavailable honesty.
    write_local_config(repo.path(), "cloud", "");
    let remote_unauth = run_cli(
        repo.path(),
        custody.path(),
        &["config", "effective", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_ORIGIN_ENV, "https://control.acme.example")],
    );
    assert!(remote_unauth.status.success());
    let ru_json: Value = serde_json::from_slice(&remote_unauth.stdout).unwrap();
    assert_eq!(ru_json["backend"]["mode"], "remote");
    assert_eq!(ru_json["backend"]["offline_local_first"], false);
    assert_eq!(ru_json["backend"]["remote_policy_status"], "unavailable");
    assert_eq!(ru_json["delivery_policy"]["mode"], "observe_only");
    assert_eq!(
        ru_json["delivery_policy"]["source"],
        "fail_closed_unauthenticated"
    );

    // 3. Remote backend authenticated with non-secret remote snapshot (secret_refs slot names only).
    let snap_dir = TempDir::new().unwrap();
    let snap_path = snap_dir.path().join("effective-snapshot.json");
    let valid_snapshot = RemoteEffectivePolicySnapshot {
        delivery_mode: Some(DeliveryPolicyMode::OperatorGovernedExecute),
        pii_guard_mode: Some("redact_and_block".to_string()),
        egress_default_deny: Some(true),
        allowed_egress_hosts: vec!["registry.acme.example".to_string()],
        secret_refs: vec![SecretRefV1 {
            schema: SECRET_REF_SCHEMA_VERSION.to_string(),
            slot_name: "OIDC_WORKLOAD_SIGNING_REF".to_string(),
            scope: "repository".to_string(),
            configured: true,
            source: "remote_vault_ref".to_string(),
        }],
        read_only_observation_enabled: Some(true),
        intake_enabled: Some(true),
        principal_role_override: None,
        require_aal2_for_mutations: Some(true),
        assurance: None,
    };
    fs::write(
        &snap_path,
        serde_json::to_string_pretty(&valid_snapshot).unwrap(),
    )
    .unwrap();

    let login = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "spiffe",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--subject",
            "spiffe://acme.example/ns/ci/sa/governor",
            "--delegating-human",
            "lead@acme.example",
            "--role",
            "contributor",
            "--remote-snapshot",
            snap_path.to_str().unwrap(),
            "--format",
            "json",
        ],
        None,
        &[
            (ENTERPRISE_AUTH_ORIGIN_ENV, "https://control.acme.example"),
            (ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000"),
        ],
    );
    assert!(
        login.status.success(),
        "remote login failed: {}",
        String::from_utf8_lossy(&login.stderr)
    );

    let merged = run_cli(
        repo.path(),
        custody.path(),
        &["config", "effective", "--format", "json"],
        None,
        &[
            (ENTERPRISE_AUTH_ORIGIN_ENV, "https://control.acme.example"),
            (ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100"),
        ],
    );
    assert!(merged.status.success());
    let m_json: Value = serde_json::from_slice(&merged.stdout).unwrap();
    assert_eq!(m_json["backend"]["remote_policy_status"], "observed");
    assert_eq!(m_json["principal"]["authenticated"], true);
    assert_eq!(m_json["principal"]["role"], "contributor");
    assert_eq!(m_json["principal"]["dpop_bound"], true);
    assert_eq!(
        m_json["delivery_policy"]["mode"],
        "operator_governed_execute"
    );
    assert_eq!(m_json["delivery_policy"]["source"], "remote_merged");
    assert_eq!(
        m_json["data_governance"]["secret_refs"][0]["schema"],
        SECRET_REF_SCHEMA_VERSION
    );
    assert_eq!(
        m_json["data_governance"]["secret_refs"][0]["slot_name"],
        "OIDC_WORKLOAD_SIGNING_REF"
    );
    assert_eq!(m_json["observation_capabilities"]["intake_enabled"], true);

    // 4. --offline flag forces unavailable honesty in remote mode even when session snapshot exists.
    let offline_merged = run_cli(
        repo.path(),
        custody.path(),
        &["config", "effective", "--offline", "--format", "json"],
        None,
        &[
            (ENTERPRISE_AUTH_ORIGIN_ENV, "https://control.acme.example"),
            (ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100"),
        ],
    );
    assert!(offline_merged.status.success());
    let om_json: Value = serde_json::from_slice(&offline_merged.stdout).unwrap();
    assert_eq!(om_json["backend"]["remote_policy_status"], "unavailable");
    assert_eq!(
        om_json["observation_capabilities"]["remote_observation_status"],
        "unavailable"
    );

    // 5. Negative control: remote snapshot carrying plaintext secret values fails closed!
    let leaky_snapshot = serde_json::json!({
        "delivery_mode": "observe_only",
        "secret_refs": [{
            "schema": "decapod.secret.ref.v1",
            "slot_name": "DB_SECRET",
            "scope": "repository",
            "configured": true,
            "source": "remote_vault_ref",
            "value": "sk-live-super-secret-plaintext"
        }]
    })
    .to_string();
    let leak_err = parse_remote_policy_snapshot(&leaky_snapshot)
        .unwrap_err()
        .to_string();
    assert!(
        leak_err.contains(ERR_EFFECTIVE_CONFIG_SECRET_LEAK),
        "expected {ERR_EFFECTIVE_CONFIG_SECRET_LEAK}, got: {leak_err}"
    );

    // 6. Explicitly read-only CLI: no org/billing/IdP mutation subcommands exist under `decapod config`.
    for forbidden in ["set", "billing", "idp", "org"] {
        let out = run_cli(
            repo.path(),
            custody.path(),
            &["config", forbidden],
            None,
            &[],
        );
        assert!(
            !out.status.success(),
            "`decapod config {forbidden}` must not exist (strictly read-only)"
        );
    }
}

#[test]
fn physical_zero_write_invariance_and_offline_zero_egress_for_cli_and_rpc() {
    let repo = TempDir::new().expect("repo");
    let custody_parent = TempDir::new().expect("custody_parent");
    // Point auth session dir to a nonexistent path to prove read-only calls NEVER even create it!
    let nonexistent_custody = custody_parent.path().join("never-created-auth-dir");
    write_local_config(repo.path(), "local", "");

    // Set up loopback HTTP trap proxy to prove zero network egress in local mode.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind trap");
    listener.set_nonblocking(true).unwrap();
    let proxy_addr = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits_c = Arc::clone(&hits);
    let stop_c = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop_c.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    hits_c.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 32];
                    let _ = stream.read(&mut buf);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let repo_before = snapshot_tree(repo.path());
    let custody_before = snapshot_tree(custody_parent.path());

    let proxy_env = [
        ("HTTP_PROXY", proxy_addr.as_str()),
        ("HTTPS_PROXY", proxy_addr.as_str()),
        ("ALL_PROXY", proxy_addr.as_str()),
    ];

    // Exercise ALL read-only CLI and session-free RPC surfaces.
    for args in [
        &["auth", "status", "--format", "json"][..],
        &["auth", "whoami", "--format", "json"][..],
        &["config", "effective", "--format", "json"][..],
        &["rpc", "--op", "auth.status"][..],
        &["rpc", "--op", "auth.whoami"][..],
        &["rpc", "--op", "config.effective"][..],
    ] {
        let out = run_cli(repo.path(), &nonexistent_custody, args, None, &proxy_env);
        assert!(
            out.status.success(),
            "read-only command {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "invalid JSON from {:?}: {e}\nstdout: {}",
                args,
                String::from_utf8_lossy(&out.stdout)
            )
        });
        if args[0] == "rpc" {
            assert_eq!(parsed["success"], true, "RPC {:?} must succeed", args);
        }
    }

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();

    // Zero network hits!
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "local-first read-only auth/config commands must trigger zero network egress"
    );
    // Physical zero-write invariance inside repo AND in session custody parent!
    assert_eq!(
        snapshot_tree(repo.path()),
        repo_before,
        "read-only auth/config CLI & RPC must make ZERO writes in repository or .decapod/"
    );
    assert_eq!(
        snapshot_tree(custody_parent.path()),
        custody_before,
        "read-only auth/config CLI & RPC must NOT create session directories or files"
    );
    assert!(
        !repo.path().join(".decapod/data").exists(),
        ".decapod/data must never be initialized by read-only auth/config commands"
    );
    assert!(!nonexistent_custody.exists());
}

#[test]
fn interop_manifest_advertises_session_free_read_only_auth_and_config_rpcs() {
    let manifest = interop::builtin_manifest();
    for op in ["auth.status", "auth.whoami", "config.effective"] {
        assert!(
            interop::RPC_OPS.contains(&op),
            "interop::RPC_OPS must include {op}"
        );
        let cap = manifest
            .capabilities
            .iter()
            .find(|c| c.id == format!("rpc:{op}"))
            .unwrap_or_else(|| panic!("builtin_manifest missing rpc:{op}"));
        let mapping = cap.implementation.as_ref().expect("implementation mapping");
        assert!(mapping.read_only, "{op} must be read_only = true");
        assert!(
            !mapping.session_required,
            "{op} must be session_required = false"
        );
    }
}

#[test]
fn library_api_observer_role_narrows_effective_delivery_policy_to_observe_only() {
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    write_local_config(repo.path(), "local", "standing_pr_merge = true\n");

    // Directly test library seam with Observer principal role -> delivery_policy must narrow to ObserveOnly.
    // Use subprocess-isolated CLI login so process env isn't mutated globally across parallel tests.
    let login = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "saml",
            "--mode",
            "pkce",
            "--subject",
            "auditor@acme.example",
            "--role",
            "observer",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(login.status.success());

    let eff = run_cli(
        repo.path(),
        custody.path(),
        &["config", "effective", "--format", "json"],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000010")],
    );
    assert!(eff.status.success());
    let eff_json: Value = serde_json::from_slice(&eff.stdout).unwrap();
    assert_eq!(eff_json["principal"]["role"], "observer");
    assert_eq!(eff_json["delivery_policy"]["mode"], "observe_only");

    // Smoke-check direct Rust types compile cleanly and enforce expected invariants.
    let _ = (
        AuthLoginInput {
            idp: "oidc".into(),
            mode: AuthFlowMode::Workload,
            principal_kind: Some(PrincipalKind::Workload),
            subject_id: Some("spiffe://acme.example/ns/ci/sa/w".into()),
            delegating_human: None,
            role: PrincipalRole::Contributor,
            org_scopes: vec![],
            repo_scopes: vec![],
            aal: AssuranceLevel::Aal1,
            ttl_seconds: 600,
            revocation_epoch: 1,
            delegator_revocation_epoch: None,
            credential_type: Some(AuthCredentialType::SpiffeSvid),
            assertion_payload: None,
            origin_override: None,
            remote_policy_snapshot: None,
            now_epoch: Some(1_700_000_000),
        },
        AuthStepUpInput {
            challenge_id: None,
            method: "webauthn".into(),
            assertion_payload: "valid-assertion".into(),
            ttl_seconds: 300,
            now_epoch: Some(1_700_000_000),
        },
        RevocationFeed::default(),
        EffectiveConfigQuery::default(),
        BackendMode::Local,
        RemoteObservationStatus::Unobserved,
        auth_login,
        auth_logout,
        auth_status,
        auth_step_up,
        auth_verify_revocation,
        auth_whoami,
        resolve_effective_config,
    );
}

#[test]
fn revocation_coverage_distinguishes_missing_principal_missing_delegator_regressed_stale_and_valid()
{
    let repo = TempDir::new().expect("repo");
    let custody = TempDir::new().expect("custody");
    init_git_repo_with_remote(repo.path(), Some("https://github.com/acme/core.git"));
    write_local_config(repo.path(), "local", "");

    // Delegated non-human session: subject="agent-1" (epoch=5), delegating_human="human-1" (epoch=3), issued_at=1700000000.
    let login = run_cli(
        repo.path(),
        custody.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "workload",
            "--principal-kind",
            "non-human-agent",
            "--subject",
            "agent-1",
            "--delegating-human",
            "human-1",
            "--ttl-seconds",
            "1800",
            "--revocation-epoch",
            "5",
            "--delegator-revocation-epoch",
            "3",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(login.status.success(), "login failed");

    let feed_dir = TempDir::new().unwrap();
    let run_feed = |name: &str, payload: Value, now_s: &str| {
        let p = feed_dir.path().join(name);
        fs::write(&p, payload.to_string()).unwrap();
        run_cli(
            repo.path(),
            custody.path(),
            &[
                "auth",
                "verify-revocation",
                "--epoch-file",
                p.to_str().unwrap(),
                "--format",
                "json",
            ],
            None,
            &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, now_s)],
        )
    };

    // 1. Empty maps with authority_observed=true -> REVOCATION_SUBJECT_COVERAGE_MISSING.
    let empty_out = run_feed(
        "empty.json",
        serde_json::json!({
            "principal_epochs": {},
            "delegator_epochs": {},
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!empty_out.status.success());
    assert!(
        String::from_utf8_lossy(&empty_out.stderr)
            .contains(ERR_REVOCATION_SUBJECT_COVERAGE_MISSING),
        "stderr={}",
        String::from_utf8_lossy(&empty_out.stderr)
    );

    // 2. Principal covered, delegator missing -> REVOCATION_DELEGATOR_COVERAGE_MISSING.
    let missing_del = run_feed(
        "missing_delegator.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": {},
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!missing_del.status.success());
    assert!(
        String::from_utf8_lossy(&missing_del.stderr)
            .contains(ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING),
        "stderr={}",
        String::from_utf8_lossy(&missing_del.stderr)
    );

    // 3. Unscoped scalar fallback must NOT mask missing per-subject entry when maps are present.
    let scalar_mask_principal = run_feed(
        "scalar_mask_principal.json",
        serde_json::json!({
            "principal_epochs": { "other-agent": 5 },
            "delegator_epochs": { "human-1": 3 },
            "principal_epoch": 5,
            "delegator_epoch": 3,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!scalar_mask_principal.status.success());
    assert!(
        String::from_utf8_lossy(&scalar_mask_principal.stderr)
            .contains(ERR_REVOCATION_SUBJECT_COVERAGE_MISSING),
        "stderr={}",
        String::from_utf8_lossy(&scalar_mask_principal.stderr)
    );

    let scalar_mask_delegator = run_feed(
        "scalar_mask_delegator.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": { "other-human": 3 },
            "delegator_epoch": 3,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!scalar_mask_delegator.status.success());
    assert!(
        String::from_utf8_lossy(&scalar_mask_delegator.stderr)
            .contains(ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING),
        "stderr={}",
        String::from_utf8_lossy(&scalar_mask_delegator.stderr)
    );

    // 4. Explicit require_subject_scoped_coverage=true refuses scalar-only feeds even with empty maps.
    let strict_scoped = run_feed(
        "strict_scoped.json",
        serde_json::json!({
            "principal_epochs": {},
            "delegator_epochs": {},
            "principal_epoch": 5,
            "delegator_epoch": 3,
            "require_subject_scoped_coverage": true,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!strict_scoped.status.success());
    assert!(
        String::from_utf8_lossy(&strict_scoped.stderr)
            .contains(ERR_REVOCATION_SUBJECT_COVERAGE_MISSING),
        "stderr={}",
        String::from_utf8_lossy(&strict_scoped.stderr)
    );

    // 5. Regressed principal epoch (2 < 5) -> REVOCATION_COVERAGE_STALE_OR_REGRESSED.
    let regressed_principal = run_feed(
        "regressed_principal.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 2 },
            "delegator_epochs": { "human-1": 3 },
            "observed_at_epoch": 1700000050,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!regressed_principal.status.success());
    assert!(
        String::from_utf8_lossy(&regressed_principal.stderr)
            .contains(ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED),
        "stderr={}",
        String::from_utf8_lossy(&regressed_principal.stderr)
    );

    // 6. Regressed delegator epoch (1 < 3) -> REVOCATION_COVERAGE_STALE_OR_REGRESSED.
    let regressed_delegator = run_feed(
        "regressed_delegator.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": { "human-1": 1 },
            "observed_at_epoch": 1700000050,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!regressed_delegator.status.success());
    assert!(
        String::from_utf8_lossy(&regressed_delegator.stderr)
            .contains(ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED),
        "stderr={}",
        String::from_utf8_lossy(&regressed_delegator.stderr)
    );

    // 7. Stale observed_at_epoch predating session issuance (1699999000 < 1700000000) -> REVOCATION_COVERAGE_STALE_OR_REGRESSED.
    let stale_pre_issue = run_feed(
        "stale_pre_issue.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": { "human-1": 3 },
            "observed_at_epoch": 1699999000,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(!stale_pre_issue.status.success());
    assert!(
        String::from_utf8_lossy(&stale_pre_issue.stderr)
            .contains(ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED),
        "stderr={}",
        String::from_utf8_lossy(&stale_pre_issue.stderr)
    );

    // 8. Stale observed_at_epoch exceeding freshness bound (now - obs = 400 > 300s) -> REVOCATION_COVERAGE_STALE_OR_REGRESSED.
    let stale_age = run_feed(
        "stale_age.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": { "human-1": 3 },
            "observed_at_epoch": 1700000050,
            "revoked_subjects": []
        }),
        "1700000451",
    );
    assert!(!stale_age.status.success());
    assert!(
        String::from_utf8_lossy(&stale_age.stderr)
            .contains(ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED),
        "stderr={}",
        String::from_utf8_lossy(&stale_age.stderr)
    );

    // 9. Complete, fresh, non-regressed coverage -> Valid!
    let valid_out = run_feed(
        "valid_complete.json",
        serde_json::json!({
            "principal_epochs": { "agent-1": 5 },
            "delegator_epochs": { "human-1": 3 },
            "observed_at_epoch": 1700000050,
            "revoked_subjects": []
        }),
        "1700000100",
    );
    assert!(
        valid_out.status.success(),
        "complete fresh coverage must verify valid; stderr={}",
        String::from_utf8_lossy(&valid_out.stderr)
    );
    let valid_json: Value = serde_json::from_slice(&valid_out.stdout).unwrap();
    assert_eq!(valid_json["verified_valid"], true);
    assert_eq!(valid_json["revocation_status"], "valid");
    assert_eq!(valid_json["coverage_complete"], true);
    assert_eq!(valid_json["observed_principal_epoch"], 5);
    assert_eq!(valid_json["observed_delegator_epoch"], 3);
    assert_eq!(valid_json["observed_at_epoch"], 1700000050);

    // 10. Non-delegated session requires principal coverage only and succeeds with complete fresh principal entry.
    let repo_human = TempDir::new().expect("repo_human");
    let custody_human = TempDir::new().expect("custody_human");
    init_git_repo_with_remote(repo_human.path(), Some("https://github.com/acme/human.git"));
    write_local_config(repo_human.path(), "local", "");
    let login_human = run_cli(
        repo_human.path(),
        custody_human.path(),
        &[
            "auth",
            "login",
            "--idp",
            "oidc",
            "--mode",
            "device",
            "--subject",
            "solo@acme.example",
            "--ttl-seconds",
            "1800",
            "--revocation-epoch",
            "4",
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000000")],
    );
    assert!(login_human.status.success());
    let human_feed = feed_dir.path().join("human_valid.json");
    fs::write(
        &human_feed,
        serde_json::json!({
            "principal_epochs": { "solo@acme.example": 4 },
            "observed_at_epoch": 1700000050,
            "revoked_subjects": []
        })
        .to_string(),
    )
    .unwrap();
    let human_ok = run_cli(
        repo_human.path(),
        custody_human.path(),
        &[
            "auth",
            "verify-revocation",
            "--epoch-file",
            human_feed.to_str().unwrap(),
            "--format",
            "json",
        ],
        None,
        &[(ENTERPRISE_AUTH_NOW_EPOCH_ENV, "1700000100")],
    );
    assert!(human_ok.status.success());
    let human_json: Value = serde_json::from_slice(&human_ok.stdout).unwrap();
    assert_eq!(human_json["verified_valid"], true);
    assert_eq!(human_json["coverage_complete"], true);
}
