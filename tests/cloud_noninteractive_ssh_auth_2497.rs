//! Automated integration tests for admin-approved non-interactive cloud
//! authentication via SSH key challenge-response and local seat-scoped session
//! tokens (#2497).

use decapod::core::cloud_dpop::DeviceKeyStore;
use decapod::core::cloud_ssh_auth::{
    AdminNonInteractiveApproval, CLOUD_SSH_CHALLENGE_SCHEMA, ChallengeReplayGuard,
    NonInteractiveAuthDiagnostic, NonInteractiveAuthErrorCode, NonInteractiveAuthMethod,
    NonInteractiveAuthTransport, SEAT_SESSION_DIR_ENV, SeatSessionGrant, SeatSessionRecord,
    SeatSessionStore, SshChallenge, SshChallengeRequest, SshChallengeResponse,
    authenticate_noninteractive_with_transport, now_unix_epoch,
    revoke_noninteractive_session_with_transport, ssh_public_key_fingerprint,
    validate_admin_approval, verify_ssh_challenge_signature,
};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn resolve_decapod_bin() -> PathBuf {
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let path = Path::new(&runfiles_dir).join("_main").join("decapod");
        if path.is_file() {
            return path;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let path = parent.join("decapod");
        if path.is_file() {
            return path;
        }
    }
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    Path::new(cargo_bin)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(cargo_bin))
}

fn generate_ssh_ed25519_keypair(dir: &Path, name: &str) -> (PathBuf, String, String) {
    let priv_path = dir.join(name);
    let out = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&priv_path)
        .output()
        .expect("run ssh-keygen");
    assert!(
        out.status.success(),
        "ssh-keygen failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pub_key = fs::read_to_string(dir.join(format!("{name}.pub")))
        .unwrap()
        .trim()
        .to_string();
    let fp = ssh_public_key_fingerprint(&pub_key).expect("ssh fingerprint");
    (priv_path, pub_key, fp)
}

struct MockControlPlaneState {
    approval: Option<AdminNonInteractiveApproval>,
    registered_pub_keys: Vec<String>,
    replay_guard: ChallengeReplayGuard,
    now_epoch: i64,
    transient_fail_refresh: bool,
    revoked_sessions: Vec<String>,
    issued_counter: u32,
}

struct MockNonInteractiveTransport {
    state: Mutex<MockControlPlaneState>,
}

impl NonInteractiveAuthTransport for MockNonInteractiveTransport {
    fn request_ssh_challenge(
        &self,
        request: &SshChallengeRequest,
    ) -> Result<SshChallenge, NonInteractiveAuthDiagnostic> {
        let mut st = self.state.lock().unwrap();
        validate_admin_approval(
            st.approval.as_ref(),
            &request.user_id,
            &request.organization_id,
            &request.repository,
            Some(&request.ssh_key_fingerprint),
            st.now_epoch,
        )?;
        st.issued_counter += 1;
        Ok(SshChallenge {
            schema_version: CLOUD_SSH_CHALLENGE_SCHEMA.to_string(),
            challenge_id: format!("chal-2497-{}", st.issued_counter),
            nonce: format!("nonce-2497-single-use-{:08}", st.issued_counter),
            origin: request.origin.clone(),
            organization_id: request.organization_id.clone(),
            repository: request.repository.clone(),
            user_id: request.user_id.clone(),
            device_jkt: request.device_jkt.clone(),
            issued_at_epoch: st.now_epoch,
            expires_at_epoch: st.now_epoch + 180,
        })
    }

    fn exchange_ssh_challenge(
        &self,
        response: &SshChallengeResponse,
    ) -> Result<SeatSessionGrant, NonInteractiveAuthDiagnostic> {
        let mut st = self.state.lock().unwrap();
        response.challenge.validate_freshness(st.now_epoch)?;
        st.replay_guard.consume(&response.challenge.challenge_id)?;
        validate_admin_approval(
            st.approval.as_ref(),
            &response.challenge.user_id,
            &response.challenge.organization_id,
            &response.challenge.repository,
            Some(&response.ssh_key_fingerprint),
            st.now_epoch,
        )?;
        verify_ssh_challenge_signature(
            response,
            &response.challenge.user_id,
            &st.registered_pub_keys,
        )?;
        let grant_ref = st.approval.as_ref().unwrap().clone();
        st.issued_counter += 1;
        let idx = st.issued_counter;
        Ok(SeatSessionGrant {
            session_id: format!("seat-sess-{idx}"),
            approval_id: grant_ref.approval_id,
            user_id: grant_ref.user_id,
            seat_id: grant_ref.seat_id,
            organization_id: grant_ref.organization_id,
            allowed_repositories: grant_ref.allowed_repositories,
            device_jkt: response.challenge.device_jkt.clone(),
            ssh_key_fingerprint: response.ssh_key_fingerprint.clone(),
            auth_method: NonInteractiveAuthMethod::SshChallengeResponse,
            access_token: format!("secret_access_tok_2497_{idx}"),
            refresh_token: format!("secret_refresh_tok_2497_{idx}"),
            issued_at_epoch: st.now_epoch,
            expires_at_epoch: st.now_epoch + 3_600,
        })
    }

    fn refresh_seat_session(
        &self,
        record: &SeatSessionRecord,
    ) -> Result<SeatSessionGrant, NonInteractiveAuthDiagnostic> {
        let mut st = self.state.lock().unwrap();
        if st.transient_fail_refresh {
            return Err(NonInteractiveAuthDiagnostic::transient_transport(
                Some(&record.organization_id),
                Some(&record.repository),
                "Temporary upstream timeout while refreshing seat session.",
            ));
        }
        if st.revoked_sessions.contains(&record.session_id) {
            return Err(NonInteractiveAuthDiagnostic::revoked(
                Some(&record.organization_id),
                Some(&record.repository),
                "Seat session was revoked on the control plane.",
            ));
        }
        validate_admin_approval(
            st.approval.as_ref(),
            &record.user_id,
            &record.organization_id,
            &record.repository,
            Some(&record.ssh_key_fingerprint),
            st.now_epoch,
        )?;
        st.issued_counter += 1;
        let idx = st.issued_counter;
        Ok(SeatSessionGrant {
            session_id: record.session_id.clone(),
            approval_id: record.approval_id.clone(),
            user_id: record.user_id.clone(),
            seat_id: record.seat_id.clone(),
            organization_id: record.organization_id.clone(),
            allowed_repositories: record.allowed_repositories.clone(),
            device_jkt: record.device_jkt.clone(),
            ssh_key_fingerprint: record.ssh_key_fingerprint.clone(),
            auth_method: NonInteractiveAuthMethod::SeatSessionToken,
            access_token: format!("secret_rotated_access_tok_2497_{idx}"),
            refresh_token: format!("secret_rotated_refresh_tok_2497_{idx}"),
            issued_at_epoch: st.now_epoch,
            expires_at_epoch: st.now_epoch + 3_600,
        })
    }

    fn revoke_seat_session(
        &self,
        record: &SeatSessionRecord,
    ) -> Result<(), NonInteractiveAuthDiagnostic> {
        let mut st = self.state.lock().unwrap();
        st.revoked_sessions.push(record.session_id.clone());
        Ok(())
    }
}

#[test]
fn ssh_challenge_response_enrollment_refresh_revocation_and_zero_secret_leakage() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repo");
    let custody_dir = tmp.path().join("private_custody");
    let device_dir = tmp.path().join("device_keys");
    let keys_dir = tmp.path().join("ssh_keys");
    for d in [&repo_dir, &custody_dir, &device_dir, &keys_dir] {
        fs::create_dir_all(d).unwrap();
    }

    let (priv_key, pub_key, fp) = generate_ssh_ed25519_keypair(&keys_dir, "user_ed25519");
    let base_now = 1_800_000_000i64;
    let origin = "https://cloud.decapod.example";
    let org_id = "org-decapodlabs";
    let repo = "DecapodLabs/decapod";
    let user_id = "alice@decapod.example";

    let approval = AdminNonInteractiveApproval {
        approval_id: "appr-2497-01".to_string(),
        organization_id: org_id.to_string(),
        user_id: user_id.to_string(),
        seat_id: "seat-alice-01".to_string(),
        allowed_repositories: vec![repo.to_string()],
        registered_ssh_fingerprints: vec![fp.clone()],
        approved_by_admin: "admin@decapod.example".to_string(),
        approved_at_epoch: base_now - 60,
        expires_at_epoch: base_now + 86_400,
        revoked: false,
        revoked_at_epoch: None,
        revocation_reason: None,
    };

    let transport = MockNonInteractiveTransport {
        state: Mutex::new(MockControlPlaneState {
            approval: Some(approval),
            registered_pub_keys: vec![pub_key],
            replay_guard: ChallengeReplayGuard::default(),
            now_epoch: base_now,
            transient_fail_refresh: false,
            revoked_sessions: Vec::new(),
            issued_counter: 0,
        }),
    };

    let store = SeatSessionStore::with_root_dir(origin, repo, &repo_dir, &custody_dir).unwrap();
    let device_store = DeviceKeyStore::with_root_dir(origin, repo, &repo_dir, &device_dir).unwrap();

    // 1. Initial non-interactive SSH challenge-response enrollment.
    let summary = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &transport,
        origin,
        org_id,
        repo,
        user_id,
        &priv_key,
        base_now,
    )
    .expect("approved SSH challenge-response should succeed");
    assert!(summary.active);
    assert!(!summary.restart_required);
    assert_eq!(summary.approval_id, "appr-2497-01");
    assert_eq!(summary.seat_id, "seat-alice-01");
    assert_eq!(summary.refresh_count, 0);
    assert_eq!(summary.ssh_key_fingerprint, fp);

    // Verify private mode 0600 on disk and zero secrets in summary / Debug output.
    #[cfg(unix)]
    {
        let mode = fs::metadata(store.file_path())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "seat session file must be mode 0600");
    }
    let stored = store.load_readonly().unwrap().expect("stored session");
    let summary_json = serde_json::to_string(&summary).unwrap();
    let debug_text = format!("{stored:?}");
    assert!(!summary_json.contains(&stored.access_token));
    assert!(!summary_json.contains(&stored.refresh_token));
    assert!(!debug_text.contains(&stored.access_token));
    assert!(!debug_text.contains(&stored.refresh_token));
    assert!(debug_text.contains("[REDACTED]"));

    // 2. Re-authenticating while active reuses local seat session with zero extra exchanges.
    let reused = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &transport,
        origin,
        org_id,
        repo,
        user_id,
        &priv_key,
        base_now + 100,
    )
    .expect("active local seat session should be reused");
    assert_eq!(reused.session_id, summary.session_id);
    assert_eq!(reused.refresh_count, 0);

    // 3. Transient transport failure during refresh preserves saved session (no restart_required).
    let after_expiry = base_now + 3_700;
    {
        let mut st = transport.state.lock().unwrap();
        st.now_epoch = after_expiry;
        st.transient_fail_refresh = true;
    }
    let transient_err = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &transport,
        origin,
        org_id,
        repo,
        user_id,
        &priv_key,
        after_expiry,
    )
    .expect_err("transient failure must surface typed error");
    assert_eq!(
        transient_err.code,
        NonInteractiveAuthErrorCode::TransientTransportFailure
    );
    assert!(transient_err.retryable);
    assert!(!transient_err.restart_required);
    assert!(
        store.load_readonly().unwrap().is_some(),
        "transient failure must preserve local seat session"
    );

    // 4. Once transport recovers, refresh rotates token cleanly without restart_required.
    {
        let mut st = transport.state.lock().unwrap();
        st.transient_fail_refresh = false;
    }
    let refreshed = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &transport,
        origin,
        org_id,
        repo,
        user_id,
        &priv_key,
        after_expiry,
    )
    .expect("refresh after recovery should rotate session cleanly");
    assert!(refreshed.active);
    assert!(!refreshed.restart_required);
    assert_eq!(refreshed.refresh_count, 1);
    let stored_after = store.load_readonly().unwrap().unwrap();
    assert_ne!(stored_after.access_token, stored.access_token);
    assert_ne!(stored_after.refresh_token, stored.refresh_token);

    // 5. Immediate revocation purges local token custody and blocks reuse.
    assert!(
        revoke_noninteractive_session_with_transport(&store, &transport)
            .expect("revocation should succeed")
    );
    assert!(store.load_readonly().unwrap().is_none());
}

#[test]
fn fail_closed_enforcement_for_approval_revocation_expiry_scope_rogue_key_and_replay() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repo");
    let custody_dir = tmp.path().join("private_custody");
    let device_dir = tmp.path().join("device_keys");
    let keys_dir = tmp.path().join("ssh_keys");
    for d in [&repo_dir, &custody_dir, &device_dir, &keys_dir] {
        fs::create_dir_all(d).unwrap();
    }

    let (good_key, good_pub, good_fp) = generate_ssh_ed25519_keypair(&keys_dir, "good_ed25519");
    let (rogue_key, _rogue_pub, _rogue_fp) =
        generate_ssh_ed25519_keypair(&keys_dir, "rogue_ed25519");
    let now = 1_800_000_000i64;
    let origin = "https://cloud.decapod.example";
    let org_id = "org-decapodlabs";
    let repo = "DecapodLabs/decapod";
    let user_id = "bob@decapod.example";

    let store = SeatSessionStore::with_root_dir(origin, repo, &repo_dir, &custody_dir).unwrap();
    let device_store = DeviceKeyStore::with_root_dir(origin, repo, &repo_dir, &device_dir).unwrap();

    // 1. Missing admin approval -> approval_required.
    let no_approval_transport = MockNonInteractiveTransport {
        state: Mutex::new(MockControlPlaneState {
            approval: None,
            registered_pub_keys: vec![good_pub.clone()],
            replay_guard: ChallengeReplayGuard::default(),
            now_epoch: now,
            transient_fail_refresh: false,
            revoked_sessions: Vec::new(),
            issued_counter: 0,
        }),
    };
    let err = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &no_approval_transport,
        origin,
        org_id,
        repo,
        user_id,
        &good_key,
        now,
    )
    .unwrap_err();
    assert_eq!(err.code, NonInteractiveAuthErrorCode::ApprovalRequired);
    assert!(!err.retryable);
    assert!(!err.restart_required);

    // 2. Revoked approval -> revoked.
    let base_approval = AdminNonInteractiveApproval {
        approval_id: "appr-2497-bob".to_string(),
        organization_id: org_id.to_string(),
        user_id: user_id.to_string(),
        seat_id: "seat-bob".to_string(),
        allowed_repositories: vec![repo.to_string()],
        registered_ssh_fingerprints: vec![good_fp.clone()],
        approved_by_admin: "admin@decapod.example".to_string(),
        approved_at_epoch: now - 100,
        expires_at_epoch: now + 3_600,
        revoked: false,
        revoked_at_epoch: None,
        revocation_reason: None,
    };
    let mut revoked = base_approval.clone();
    revoked.revoked = true;
    revoked.revocation_reason = Some("employee offboarded".to_string());
    assert_eq!(
        validate_admin_approval(Some(&revoked), user_id, org_id, repo, Some(&good_fp), now)
            .unwrap_err()
            .code,
        NonInteractiveAuthErrorCode::Revoked
    );

    // 3. Expired approval -> expired.
    let mut expired = base_approval.clone();
    expired.expires_at_epoch = now - 1;
    assert_eq!(
        validate_admin_approval(Some(&expired), user_id, org_id, repo, Some(&good_fp), now)
            .unwrap_err()
            .code,
        NonInteractiveAuthErrorCode::Expired
    );

    // 4. Out-of-org and out-of-repo scope -> scope_denied.
    assert_eq!(
        validate_admin_approval(
            Some(&base_approval),
            user_id,
            "org-other",
            repo,
            Some(&good_fp),
            now,
        )
        .unwrap_err()
        .code,
        NonInteractiveAuthErrorCode::ScopeDenied
    );
    assert_eq!(
        validate_admin_approval(
            Some(&base_approval),
            user_id,
            org_id,
            "DecapodLabs/other-repo",
            Some(&good_fp),
            now,
        )
        .unwrap_err()
        .code,
        NonInteractiveAuthErrorCode::ScopeDenied
    );

    // 5. Unregistered / rogue SSH key -> scope_denied.
    let approved_transport = MockNonInteractiveTransport {
        state: Mutex::new(MockControlPlaneState {
            approval: Some(base_approval),
            registered_pub_keys: vec![good_pub],
            replay_guard: ChallengeReplayGuard::default(),
            now_epoch: now,
            transient_fail_refresh: false,
            revoked_sessions: Vec::new(),
            issued_counter: 0,
        }),
    };
    let rogue_err = authenticate_noninteractive_with_transport(
        &store,
        &device_store,
        &approved_transport,
        origin,
        org_id,
        repo,
        user_id,
        &rogue_key,
        now,
    )
    .unwrap_err();
    assert_eq!(rogue_err.code, NonInteractiveAuthErrorCode::ScopeDenied);

    // 6. Replaying a consumed single-use challenge -> challenge_invalid.
    let mut guard = ChallengeReplayGuard::default();
    guard.consume("chal-once").expect("first consume passes");
    assert_eq!(
        guard.consume("chal-once").unwrap_err().code,
        NonInteractiveAuthErrorCode::ChallengeInvalid
    );
}

#[test]
fn private_custody_refuses_in_repo_symlink_and_world_readable_session_files() {
    let tmp = tempfile::tempdir().unwrap();
    let repo_dir = tmp.path().join("repo");
    let inside_repo = repo_dir.join(".decapod/seat-sessions");
    fs::create_dir_all(&inside_repo).unwrap();

    // 1. Inside-repository storage path must fail closed.
    let err = SeatSessionStore::with_root_dir(
        "https://cloud.decapod.example",
        "DecapodLabs/decapod",
        &repo_dir,
        &inside_repo,
    )
    .unwrap_err();
    assert!(err.to_string().contains("SEAT_SESSION_PATH_FORBIDDEN"));

    // 2. Mode 0644 file must fail closed on load_readonly.
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    let store = SeatSessionStore::with_root_dir(
        "https://cloud.decapod.example",
        "DecapodLabs/decapod",
        &repo_dir,
        &outside,
    )
    .unwrap();
    fs::write(store.file_path(), "{}").unwrap();
    #[cfg(unix)]
    {
        fs::set_permissions(store.file_path(), fs::Permissions::from_mode(0o644)).unwrap();
        let perm_err = store.load_readonly().unwrap_err();
        assert!(
            perm_err
                .to_string()
                .contains("SEAT_SESSION_PERMISSIONS_INSECURE")
        );
    }

    // 3. Symlinked session file must fail closed.
    #[cfg(unix)]
    {
        let target = tmp.path().join("target.json");
        fs::write(&target, "{}").unwrap();
        fs::remove_file(store.file_path()).unwrap();
        std::os::unix::fs::symlink(&target, store.file_path()).unwrap();
        let sym_err = store.load_readonly().unwrap_err();
        assert!(
            sym_err
                .to_string()
                .contains("SEAT_SESSION_SYMLINK_FORBIDDEN")
        );
    }
}

#[test]
fn real_cli_noninteractive_login_seat_token_stdin_status_and_logout_emit_zero_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    let home = tmp.path().join("home");
    let seat_dir = tmp.path().join("seat_sessions");
    let keys_dir = tmp.path().join("keys");
    for d in [&repo, &home, &seat_dir, &keys_dir] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(repo.join("README.md"), "# cli non-interactive auth test\n").unwrap();

    for args in [
        &["init", "--quiet", "--initial-branch=master"][..],
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/DecapodLabs/decapod.git",
        ][..],
        &["add", "README.md"][..],
        &["commit", "--quiet", "-m", "init"][..],
    ] {
        let out = Command::new("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Auth Test",
                "-c",
                "user.email=auth@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} failed");
    }

    let run_decapod = |args: &[&str], stdin_bytes: Option<&[u8]>| -> (bool, String, String) {
        let mut cmd = Command::new(resolve_decapod_bin());
        cmd.current_dir(&repo)
            .args(args)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", home.join("xdg_data"))
            .env("XDG_CONFIG_HOME", home.join("xdg_config"))
            .env("DECAPOD_TEST_MODE", "1")
            .env("DECAPOD_CLOUD_TEST_ORIGIN", "http://127.0.0.1:41999")
            .env(SEAT_SESSION_DIR_ENV, &seat_dir)
            .env("DECAPOD_CLAIM_AUTORUN", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if stdin_bytes.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().expect("spawn decapod");
        if let Some(bytes) = stdin_bytes
            && let Some(mut stdin) = child.stdin.take()
        {
            stdin.write_all(bytes).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };

    let (init_ok, _, init_err) = run_decapod(
        &["init", "--force", "--no-container-workspaces", "--no-ci"],
        None,
    );
    assert!(init_ok, "init failed: {init_err}");

    let (priv_key, _pub_key, fp) = generate_ssh_ed25519_keypair(&keys_dir, "cli_ed25519");

    // 1. Unapproved --non-interactive --ssh-key fails closed with approval_required JSON.
    let (ok_unapproved, stdout_unapproved, stderr_unapproved) = run_decapod(
        &[
            "cloud",
            "--format",
            "json",
            "login",
            "--non-interactive",
            "--ssh-key",
            priv_key.to_str().unwrap(),
        ],
        None,
    );
    assert!(!ok_unapproved);
    let diag: Value = serde_json::from_str(stdout_unapproved.trim())
        .unwrap_or_else(|e| panic!("failed to parse stdout JSON ({e}); stdout={stdout_unapproved:?}; stderr={stderr_unapproved:?}"));
    assert_eq!(diag["code"], "approval_required");
    assert_eq!(diag["restart_required"], false);

    // 2. Ingest admin-approved seat-scoped session token via --seat-token-stdin (never argv).
    let now = now_unix_epoch();
    let secret_access = "decapod_seat_access_secret_2497_DO_NOT_LEAK";
    let secret_refresh = "decapod_seat_refresh_secret_2497_DO_NOT_LEAK";
    let grant = SeatSessionGrant {
        session_id: "seat-cli-2497".to_string(),
        approval_id: "appr-cli-2497".to_string(),
        user_id: "headless@decapod.example".to_string(),
        seat_id: "seat-headless-01".to_string(),
        organization_id: "org-decapodlabs".to_string(),
        allowed_repositories: vec!["DecapodLabs/decapod".to_string()],
        device_jkt: "jkt-cli-2497".to_string(),
        ssh_key_fingerprint: fp,
        auth_method: NonInteractiveAuthMethod::SeatSessionToken,
        access_token: secret_access.to_string(),
        refresh_token: secret_refresh.to_string(),
        issued_at_epoch: now - 5,
        expires_at_epoch: now + 3_600,
    };
    let grant_bytes = serde_json::to_vec(&grant).unwrap();
    let (ok_ingest, stdout_ingest, stderr_ingest) = run_decapod(
        &[
            "cloud",
            "--format",
            "json",
            "login",
            "--non-interactive",
            "--seat-token-stdin",
        ],
        Some(&grant_bytes),
    );
    assert!(
        ok_ingest,
        "ingest failed:\n{stdout_ingest}\n{stderr_ingest}"
    );
    assert!(!stdout_ingest.contains(secret_access));
    assert!(!stdout_ingest.contains(secret_refresh));
    assert!(!stderr_ingest.contains(secret_access));
    assert!(!stderr_ingest.contains(secret_refresh));
    let ingested: Value = serde_json::from_str(stdout_ingest.trim()).unwrap();
    assert_eq!(ingested["status"], "active");
    assert_eq!(ingested["session_id"], "seat-cli-2497");
    assert_eq!(ingested["restart_required"], false);

    // 3. Subsequent `decapod cloud login --non-interactive` reuses saved seat session cleanly.
    let (ok_reuse, stdout_reuse, stderr_reuse) = run_decapod(
        &["cloud", "--format", "json", "login", "--non-interactive"],
        None,
    );
    assert!(ok_reuse, "reuse failed:\n{stdout_reuse}\n{stderr_reuse}");
    assert!(!stdout_reuse.contains(secret_access));
    assert!(!stdout_reuse.contains(secret_refresh));
    let reused: Value = serde_json::from_str(stdout_reuse.trim()).unwrap();
    assert_eq!(reused["session_id"], "seat-cli-2497");
    assert_eq!(reused["active"], true);

    // 4. `decapod cloud status --format json` surfaces non-sensitive seat_session metadata.
    let (ok_status, stdout_status, stderr_status) =
        run_decapod(&["cloud", "--format", "json", "status"], None);
    assert!(
        ok_status,
        "status failed:\n{stdout_status}\n{stderr_status}"
    );
    assert!(!stdout_status.contains(secret_access));
    assert!(!stdout_status.contains(secret_refresh));
    let status_json: Value = serde_json::from_str(stdout_status.trim()).unwrap();
    assert_eq!(status_json["seat_session"]["session_id"], "seat-cli-2497");
    assert_eq!(status_json["seat_session"]["active"], true);

    // 5. `decapod cloud logout` purges local seat session cleanly.
    let (ok_logout, _, stderr_logout) = run_decapod(&["cloud", "--format", "json", "logout"], None);
    assert!(ok_logout, "logout failed: {stderr_logout}");
    let (ok_after, stdout_after, _) = run_decapod(
        &[
            "cloud",
            "--format",
            "json",
            "login",
            "--non-interactive",
            "--ssh-key",
            priv_key.to_str().unwrap(),
        ],
        None,
    );
    assert!(!ok_after);
    let after_diag: Value = serde_json::from_str(stdout_after.trim()).unwrap();
    assert_eq!(after_diag["code"], "approval_required");
}
