//! Admin-approved non-interactive cloud authentication via Git SSH-key
//! challenge-response and local seat-scoped session tokens (#2497).
//!
//! Security & Custody Invariants:
//! - Non-interactive cloud authentication is opt-in and explicitly gated by an
//!   organization administrator approval record bound to a specific user seat,
//!   organization, allowed repository set, and registered SSH public-key
//!   fingerprint.
//! - Missing approval, revoked approval/session, expired approval/session,
//!   out-of-scope organization/repository, unregistered SSH key, or replayed
//!   single-use challenge all fail closed with typed JSON diagnostics
//!   (`approval_required`, `revoked`, `scope_denied`, `expired`,
//!   `challenge_invalid`).
//! - Transient transport failures emit `transient_transport_failure`
//!   (`retryable: true`, `restart_required: false`) and preserve existing saved
//!   seat sessions without forcing a `restart_required` loop.
//! - Local seat session tokens are stored strictly outside any repository
//!   checkout in a mode-`0700` directory with mode-`0600` files (refusing
//!   symlinks and group/world-accessible permissions), and never emitted to
//!   stdout, stderr, JSON summaries, `Debug` output, logs, or repository files.

use crate::core::cloud_dpop::DeviceKeyStore;
use crate::core::error::DecapodError;
use crate::core::fs_permissions::ensure_private_dir;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub const CLOUD_NONINTERACTIVE_AUTH_SCHEMA: &str = "decapod.cloud-noninteractive-auth.v1";
pub const CLOUD_SSH_CHALLENGE_SCHEMA: &str = "decapod.cloud-ssh-challenge.v1";
pub const CLOUD_SEAT_SESSION_SCHEMA: &str = "decapod.cloud-seat-session.v1";
pub const SSH_CHALLENGE_NAMESPACE: &str = "decapod-cloud-auth";

/// Optional override for the outside-repository seat session custody root.
/// Must still resolve strictly outside any repository checkout.
pub const SEAT_SESSION_DIR_ENV: &str = "DECAPOD_CLOUD_SEAT_SESSION_DIR";

/// Default maximum lifetime for a single-use SSH challenge (5 minutes).
pub const MAX_SSH_CHALLENGE_TTL_SECS: i64 = 300;
/// Maximum allowed TTL for a short-lived seat-scoped session token (12 hours).
pub const MAX_SEAT_SESSION_TTL_SECS: i64 = 12 * 3_600;
/// Refresh safety skew window (60 seconds before expiry).
pub const SEAT_SESSION_REFRESH_SKEW_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonInteractiveAuthErrorCode {
    ApprovalRequired,
    Revoked,
    ScopeDenied,
    Expired,
    ChallengeInvalid,
    TransientTransportFailure,
}

impl NonInteractiveAuthErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "approval_required",
            Self::Revoked => "revoked",
            Self::ScopeDenied => "scope_denied",
            Self::Expired => "expired",
            Self::ChallengeInvalid => "challenge_invalid",
            Self::TransientTransportFailure => "transient_transport_failure",
        }
    }

    pub const fn is_retryable(self) -> bool {
        matches!(self, Self::TransientTransportFailure)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonInteractiveAuthDiagnostic {
    pub schema_version: Box<str>,
    pub status: Box<str>,
    pub code: NonInteractiveAuthErrorCode,
    pub retryable: bool,
    pub restart_required: bool,
    pub message: Box<str>,
    pub remediation: Box<str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<Box<str>>,
}

impl NonInteractiveAuthDiagnostic {
    pub fn new(
        code: NonInteractiveAuthErrorCode,
        message: impl Into<String>,
        remediation: impl Into<String>,
        organization_id: Option<String>,
        repository: Option<String>,
    ) -> Self {
        Self {
            schema_version: CLOUD_NONINTERACTIVE_AUTH_SCHEMA.into(),
            status: "denied".into(),
            code,
            retryable: code.is_retryable(),
            restart_required: false,
            message: message.into().into_boxed_str(),
            remediation: remediation.into().into_boxed_str(),
            organization_id: organization_id.map(String::into_boxed_str),
            repository: repository.map(String::into_boxed_str),
        }
    }

    pub fn approval_required(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        Self::new(
            NonInteractiveAuthErrorCode::ApprovalRequired,
            detail,
            "Request organization administrator approval for per-user non-interactive cloud access scoped to your seat and repository, then retry `decapod cloud login --non-interactive`.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        )
    }

    pub fn revoked(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        Self::new(
            NonInteractiveAuthErrorCode::Revoked,
            detail,
            "The non-interactive approval or seat session has been revoked. Obtain fresh organization admin approval or re-enroll before retrying.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        )
    }

    pub fn scope_denied(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        Self::new(
            NonInteractiveAuthErrorCode::ScopeDenied,
            detail,
            "Verify your user seat, organization, repository, and registered Git SSH key match the admin-approved non-interactive grant.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        )
    }

    pub fn expired(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        Self::new(
            NonInteractiveAuthErrorCode::Expired,
            detail,
            "Re-authenticate with an active admin-approved SSH key challenge-response or renew the admin approval grant.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        )
    }

    pub fn challenge_invalid(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        Self::new(
            NonInteractiveAuthErrorCode::ChallengeInvalid,
            detail,
            "Request a fresh single-use SSH challenge and sign it with your registered Git SSH key.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        )
    }

    pub fn transient_transport(org_id: Option<&str>, repo: Option<&str>, detail: &str) -> Self {
        let mut diag = Self::new(
            NonInteractiveAuthErrorCode::TransientTransportFailure,
            detail,
            "Saved local seat session custody was preserved; retry once cloud connectivity recovers without restarting enrollment.",
            org_id.map(ToOwned::to_owned),
            repo.map(ToOwned::to_owned),
        );
        diag.status = "transient_error".into();
        diag
    }
}

impl fmt::Display for NonInteractiveAuthDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for NonInteractiveAuthDiagnostic {}

/// Organization-admin-approved per-user non-interactive cloud access grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminNonInteractiveApproval {
    pub approval_id: String,
    pub organization_id: String,
    pub user_id: String,
    pub seat_id: String,
    pub allowed_repositories: Vec<String>,
    pub registered_ssh_fingerprints: Vec<String>,
    pub approved_by_admin: String,
    pub approved_at_epoch: i64,
    pub expires_at_epoch: i64,
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_reason: Option<String>,
}

/// Fail-closed validation of an admin-approved per-user seat grant.
pub fn validate_admin_approval(
    approval: Option<&AdminNonInteractiveApproval>,
    user_id: &str,
    organization_id: &str,
    repository: &str,
    ssh_key_fingerprint: Option<&str>,
    now_epoch: i64,
) -> Result<(), NonInteractiveAuthDiagnostic> {
    let Some(grant) = approval else {
        return Err(NonInteractiveAuthDiagnostic::approval_required(
            Some(organization_id),
            Some(repository),
            "Non-interactive cloud authentication requires explicit organization administrator approval for this user seat.",
        ));
    };

    if grant.approved_by_admin.trim().is_empty() || grant.approval_id.trim().is_empty() {
        return Err(NonInteractiveAuthDiagnostic::approval_required(
            Some(organization_id),
            Some(repository),
            "Non-interactive approval record is missing administrator provenance.",
        ));
    }

    if grant.revoked || grant.revoked_at_epoch.is_some() {
        let reason = grant
            .revocation_reason
            .as_deref()
            .unwrap_or("revoked by organization administrator");
        return Err(NonInteractiveAuthDiagnostic::revoked(
            Some(organization_id),
            Some(repository),
            &format!("Approval '{}' is revoked ({reason}).", grant.approval_id),
        ));
    }

    if now_epoch >= grant.expires_at_epoch {
        return Err(NonInteractiveAuthDiagnostic::expired(
            Some(organization_id),
            Some(repository),
            &format!(
                "Approval '{}' expired at epoch {}.",
                grant.approval_id, grant.expires_at_epoch
            ),
        ));
    }

    if grant.user_id != user_id {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(organization_id),
            Some(repository),
            "Requested user identity does not match the approved seat holder.",
        ));
    }

    if !grant.organization_id.eq_ignore_ascii_case(organization_id) {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(organization_id),
            Some(repository),
            "Requested organization is outside the approved non-interactive seat scope.",
        ));
    }

    let repo_allowed = grant
        .allowed_repositories
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(repository));
    if !repo_allowed {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(organization_id),
            Some(repository),
            "Requested repository is outside the admin-approved repository allowlist for this seat.",
        ));
    }

    if let Some(fp) = ssh_key_fingerprint {
        let fp_allowed = grant
            .registered_ssh_fingerprints
            .iter()
            .any(|registered| registered == fp);
        if !fp_allowed {
            return Err(NonInteractiveAuthDiagnostic::scope_denied(
                Some(organization_id),
                Some(repository),
                "Presented SSH key fingerprint is not registered under the user's verified Git identity.",
            ));
        }
    }

    Ok(())
}

/// Server-issued single-use SSH challenge bound to origin, org, repo, and device DPoP key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshChallenge {
    pub schema_version: String,
    pub challenge_id: String,
    pub nonce: String,
    pub origin: String,
    pub organization_id: String,
    pub repository: String,
    pub user_id: String,
    pub device_jkt: String,
    pub issued_at_epoch: i64,
    pub expires_at_epoch: i64,
}

impl SshChallenge {
    /// Deterministic canonical payload signed via `ssh-keygen -Y sign`.
    pub fn canonical_payload(&self) -> String {
        format!(
            "schema={}\nchallenge_id={}\nnonce={}\norigin={}\norganization_id={}\nrepository={}\nuser_id={}\ndevice_jkt={}\nissued_at={}\nexpires_at={}\n",
            self.schema_version,
            self.challenge_id,
            self.nonce,
            self.origin,
            self.organization_id,
            self.repository,
            self.user_id,
            self.device_jkt,
            self.issued_at_epoch,
            self.expires_at_epoch,
        )
    }

    pub fn validate_freshness(&self, now_epoch: i64) -> Result<(), NonInteractiveAuthDiagnostic> {
        if self.challenge_id.trim().is_empty()
            || self.nonce.trim().len() < 16
            || self.device_jkt.trim().is_empty()
        {
            return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
                Some(&self.organization_id),
                Some(&self.repository),
                "SSH challenge is missing required single-use identity or device binding fields.",
            ));
        }
        if self.expires_at_epoch <= self.issued_at_epoch
            || self.expires_at_epoch - self.issued_at_epoch > MAX_SSH_CHALLENGE_TTL_SECS
        {
            return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
                Some(&self.organization_id),
                Some(&self.repository),
                "SSH challenge lifetime exceeds bounded single-use window.",
            ));
        }
        if now_epoch >= self.expires_at_epoch {
            return Err(NonInteractiveAuthDiagnostic::expired(
                Some(&self.organization_id),
                Some(&self.repository),
                "SSH challenge expired before exchange.",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshChallengeRequest {
    pub origin: String,
    pub organization_id: String,
    pub repository: String,
    pub user_id: String,
    pub ssh_key_fingerprint: String,
    pub device_jkt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshChallengeResponse {
    pub challenge: SshChallenge,
    pub ssh_key_fingerprint: String,
    pub ssh_public_key: String,
    pub signature_armored: String,
}

/// Compute the canonical OpenSSH `SHA256:...` fingerprint for an SSH public key file or text.
pub fn ssh_public_key_fingerprint(public_key_line: &str) -> Result<String, DecapodError> {
    let trimmed = public_key_line.trim();
    if trimmed.is_empty() {
        return Err(DecapodError::ValidationError(
            "SSH public key must not be empty".to_string(),
        ));
    }
    let tmp = tempfile::tempdir().map_err(DecapodError::IoError)?;
    let pub_path = tmp.path().join("key.pub");
    fs::write(&pub_path, format!("{trimmed}\n")).map_err(DecapodError::IoError)?;
    let out = Command::new("ssh-keygen")
        .args(["-E", "sha256", "-lf"])
        .arg(&pub_path)
        .output()
        .map_err(|err| {
            DecapodError::ValidationError(format!("Failed to invoke ssh-keygen: {err}"))
        })?;
    if !out.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "ssh-keygen fingerprint extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let fp = stdout
        .split_whitespace()
        .find(|tok| tok.starts_with("SHA256:"))
        .ok_or_else(|| {
            DecapodError::ValidationError("ssh-keygen did not emit a SHA256 fingerprint".into())
        })?;
    Ok(fp.to_string())
}

/// Sign a canonical single-use SSH challenge with a local SSH private key via `ssh-keygen -Y sign`.
pub fn sign_ssh_challenge(
    challenge: &SshChallenge,
    private_key_path: &Path,
) -> Result<SshChallengeResponse, DecapodError> {
    if !private_key_path.is_file() {
        return Err(DecapodError::ValidationError(format!(
            "SSH private key not found at {}",
            private_key_path.display()
        )));
    }
    let pub_key_path = PathBuf::from(format!("{}.pub", private_key_path.display()));
    let ssh_public_key = if pub_key_path.is_file() {
        fs::read_to_string(&pub_key_path)
            .map_err(DecapodError::IoError)?
            .trim()
            .to_string()
    } else {
        let out = Command::new("ssh-keygen")
            .args(["-y", "-f"])
            .arg(private_key_path)
            .output()
            .map_err(|err| {
                DecapodError::ValidationError(format!(
                    "Failed to derive SSH public key via ssh-keygen: {err}"
                ))
            })?;
        if !out.status.success() {
            return Err(DecapodError::ValidationError(format!(
                "ssh-keygen -y failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let ssh_key_fingerprint = ssh_public_key_fingerprint(&ssh_public_key)?;

    let tmp = tempfile::tempdir().map_err(DecapodError::IoError)?;
    let payload_path = tmp.path().join("challenge.txt");
    fs::write(&payload_path, challenge.canonical_payload()).map_err(DecapodError::IoError)?;

    let out = Command::new("ssh-keygen")
        .args(["-Y", "sign", "-n", SSH_CHALLENGE_NAMESPACE, "-f"])
        .arg(private_key_path)
        .arg(&payload_path)
        .output()
        .map_err(|err| {
            DecapodError::ValidationError(format!("Failed to execute ssh-keygen -Y sign: {err}"))
        })?;
    if !out.status.success() {
        return Err(DecapodError::ValidationError(format!(
            "ssh-keygen -Y sign failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let sig_path = tmp.path().join("challenge.txt.sig");
    let signature_armored = fs::read_to_string(&sig_path).map_err(DecapodError::IoError)?;

    Ok(SshChallengeResponse {
        challenge: challenge.clone(),
        ssh_key_fingerprint,
        ssh_public_key,
        signature_armored,
    })
}

/// Verify an SSH challenge signature against an allowed principal public key using `ssh-keygen -Y verify`.
pub fn verify_ssh_challenge_signature(
    response: &SshChallengeResponse,
    expected_principal: &str,
    registered_public_keys: &[String],
) -> Result<(), NonInteractiveAuthDiagnostic> {
    let org = Some(response.challenge.organization_id.as_str());
    let repo = Some(response.challenge.repository.as_str());

    if registered_public_keys.is_empty() {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            org,
            repo,
            "No registered SSH public keys exist for this user seat.",
        ));
    }

    let computed_fp = ssh_public_key_fingerprint(&response.ssh_public_key).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(org, repo, &err.to_string())
    })?;
    if computed_fp != response.ssh_key_fingerprint {
        return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
            org,
            repo,
            "Presented SSH public key does not match declared fingerprint.",
        ));
    }

    let tmp = tempfile::tempdir().map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(org, repo, &err.to_string())
    })?;
    let signers_path = tmp.path().join("allowed_signers");
    let mut allowed_lines = String::new();
    for key in registered_public_keys {
        allowed_lines.push_str(expected_principal);
        allowed_lines.push(' ');
        allowed_lines.push_str(key.trim());
        allowed_lines.push('\n');
    }
    fs::write(&signers_path, allowed_lines).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(org, repo, &err.to_string())
    })?;

    let sig_path = tmp.path().join("challenge.sig");
    fs::write(&sig_path, &response.signature_armored).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(org, repo, &err.to_string())
    })?;

    let mut child = Command::new("ssh-keygen")
        .args([
            "-Y",
            "verify",
            "-f",
            signers_path.to_str().unwrap_or_default(),
            "-I",
            expected_principal,
            "-n",
            SSH_CHALLENGE_NAMESPACE,
            "-s",
            sig_path.to_str().unwrap_or_default(),
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| {
            NonInteractiveAuthDiagnostic::challenge_invalid(
                org,
                repo,
                &format!("ssh-keygen -Y verify unavailable: {err}"),
            )
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(response.challenge.canonical_payload().as_bytes());
    }
    let out = child.wait_with_output().map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(org, repo, &err.to_string())
    })?;
    if !out.status.success() {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            org,
            repo,
            "SSH challenge signature failed verification against registered user Git SSH keys.",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonInteractiveAuthMethod {
    SshChallengeResponse,
    SeatSessionToken,
}

/// Server-issued short-lived seat-scoped session grant.
/// Custom `Debug` strictly redacts bearer/refresh token material.
#[derive(Clone, Serialize, Deserialize)]
pub struct SeatSessionGrant {
    pub session_id: String,
    pub approval_id: String,
    pub user_id: String,
    pub seat_id: String,
    pub organization_id: String,
    pub allowed_repositories: Vec<String>,
    pub device_jkt: String,
    pub ssh_key_fingerprint: String,
    pub auth_method: NonInteractiveAuthMethod,
    pub access_token: String,
    pub refresh_token: String,
    pub issued_at_epoch: i64,
    pub expires_at_epoch: i64,
}

impl fmt::Debug for SeatSessionGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeatSessionGrant")
            .field("session_id", &self.session_id)
            .field("approval_id", &self.approval_id)
            .field("user_id", &self.user_id)
            .field("seat_id", &self.seat_id)
            .field("organization_id", &self.organization_id)
            .field("allowed_repositories", &self.allowed_repositories)
            .field("device_jkt", &self.device_jkt)
            .field("ssh_key_fingerprint", &self.ssh_key_fingerprint)
            .field("auth_method", &self.auth_method)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("issued_at_epoch", &self.issued_at_epoch)
            .field("expires_at_epoch", &self.expires_at_epoch)
            .finish()
    }
}

/// Private persisted seat-scoped session record (mode `0600` outside any repo).
/// Custom `Debug` redacts all token material.
#[derive(Clone, Serialize, Deserialize)]
pub struct SeatSessionRecord {
    pub schema_version: String,
    pub origin: String,
    pub repository: String,
    pub session_id: String,
    pub approval_id: String,
    pub user_id: String,
    pub seat_id: String,
    pub organization_id: String,
    pub allowed_repositories: Vec<String>,
    pub device_jkt: String,
    pub ssh_key_fingerprint: String,
    pub auth_method: NonInteractiveAuthMethod,
    pub access_token: String,
    pub refresh_token: String,
    pub issued_at_epoch: i64,
    pub expires_at_epoch: i64,
    pub refresh_count: u32,
    pub revoked: bool,
}

impl fmt::Debug for SeatSessionRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeatSessionRecord")
            .field("schema_version", &self.schema_version)
            .field("origin", &self.origin)
            .field("repository", &self.repository)
            .field("session_id", &self.session_id)
            .field("approval_id", &self.approval_id)
            .field("user_id", &self.user_id)
            .field("seat_id", &self.seat_id)
            .field("organization_id", &self.organization_id)
            .field("allowed_repositories", &self.allowed_repositories)
            .field("device_jkt", &self.device_jkt)
            .field("ssh_key_fingerprint", &self.ssh_key_fingerprint)
            .field("auth_method", &self.auth_method)
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("issued_at_epoch", &self.issued_at_epoch)
            .field("expires_at_epoch", &self.expires_at_epoch)
            .field("refresh_count", &self.refresh_count)
            .field("revoked", &self.revoked)
            .finish()
    }
}

/// Secret-free summary safe for CLI stdout, JSON output, RPC, and companion read-only tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatSessionSummary {
    pub schema_version: String,
    pub status: String,
    pub origin: String,
    pub repository: String,
    pub session_id: String,
    pub approval_id: String,
    pub user_id: String,
    pub seat_id: String,
    pub organization_id: String,
    pub allowed_repositories: Vec<String>,
    pub device_jkt: String,
    pub ssh_key_fingerprint: String,
    pub auth_method: NonInteractiveAuthMethod,
    pub issued_at_epoch: i64,
    pub expires_at_epoch: i64,
    pub refresh_count: u32,
    pub revoked: bool,
    pub active: bool,
    pub restart_required: bool,
}

impl SeatSessionRecord {
    pub fn from_grant(
        origin: &str,
        repository: &str,
        grant: SeatSessionGrant,
        refresh_count: u32,
    ) -> Self {
        Self {
            schema_version: CLOUD_SEAT_SESSION_SCHEMA.to_string(),
            origin: origin.to_string(),
            repository: repository.to_string(),
            session_id: grant.session_id,
            approval_id: grant.approval_id,
            user_id: grant.user_id,
            seat_id: grant.seat_id,
            organization_id: grant.organization_id,
            allowed_repositories: grant.allowed_repositories,
            device_jkt: grant.device_jkt,
            ssh_key_fingerprint: grant.ssh_key_fingerprint,
            auth_method: grant.auth_method,
            access_token: grant.access_token,
            refresh_token: grant.refresh_token,
            issued_at_epoch: grant.issued_at_epoch,
            expires_at_epoch: grant.expires_at_epoch,
            refresh_count,
            revoked: false,
        }
    }

    pub fn is_valid_at(&self, repository: &str, now_epoch: i64) -> bool {
        !self.revoked
            && now_epoch + SEAT_SESSION_REFRESH_SKEW_SECS < self.expires_at_epoch
            && self
                .allowed_repositories
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(repository))
    }

    pub fn summary(&self, now_epoch: i64) -> SeatSessionSummary {
        let active = self.is_valid_at(&self.repository, now_epoch);
        let status = if self.revoked {
            "revoked"
        } else if active {
            "active"
        } else {
            "expired"
        };
        SeatSessionSummary {
            schema_version: CLOUD_NONINTERACTIVE_AUTH_SCHEMA.to_string(),
            status: status.to_string(),
            origin: self.origin.clone(),
            repository: self.repository.clone(),
            session_id: self.session_id.clone(),
            approval_id: self.approval_id.clone(),
            user_id: self.user_id.clone(),
            seat_id: self.seat_id.clone(),
            organization_id: self.organization_id.clone(),
            allowed_repositories: self.allowed_repositories.clone(),
            device_jkt: self.device_jkt.clone(),
            ssh_key_fingerprint: self.ssh_key_fingerprint.clone(),
            auth_method: self.auth_method,
            issued_at_epoch: self.issued_at_epoch,
            expires_at_epoch: self.expires_at_epoch,
            refresh_count: self.refresh_count,
            revoked: self.revoked,
            active,
            restart_required: false,
        }
    }
}

/// Private mode-`0600` local custody store for seat-scoped non-interactive sessions.
#[derive(Debug, Clone)]
pub struct SeatSessionStore {
    file_path: PathBuf,
}

impl SeatSessionStore {
    pub fn for_project(
        origin: &str,
        repository: &str,
        project_root: &Path,
    ) -> Result<Self, DecapodError> {
        let base_dir = default_seat_session_dir()?;
        Self::with_root_dir(origin, repository, project_root, &base_dir)
    }

    pub fn with_root_dir(
        origin: &str,
        repository: &str,
        project_root: &Path,
        base_dir: &Path,
    ) -> Result<Self, DecapodError> {
        let canonical_base = canonicalize_with_tail(base_dir);
        if let Ok(canonical_project) = project_root.canonicalize()
            && canonical_base.starts_with(&canonical_project)
        {
            return Err(DecapodError::ValidationError(
                "SEAT_SESSION_PATH_FORBIDDEN: local seat session tokens must reside outside repository directories"
                    .to_string(),
            ));
        }
        let scope = scope_digest(origin, repository);
        let file_path = base_dir.join(format!("seat-session-{scope}.json"));
        Ok(Self { file_path })
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Physically zero-write readback of a stored seat session, refusing symlinks and loose permissions.
    pub fn load_readonly(&self) -> Result<Option<SeatSessionRecord>, DecapodError> {
        let meta = match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(DecapodError::IoError(err)),
        };
        if meta.file_type().is_symlink() {
            return Err(DecapodError::ValidationError(
                "SEAT_SESSION_SYMLINK_FORBIDDEN: refusing symlinked seat session token file"
                    .to_string(),
            ));
        }
        #[cfg(unix)]
        {
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(DecapodError::ValidationError(format!(
                    "SEAT_SESSION_PERMISSIONS_INSECURE: refusing seat session file with mode {mode:04o} (expected 0600)"
                )));
            }
        }
        let raw = fs::read_to_string(&self.file_path).map_err(DecapodError::IoError)?;
        let record: SeatSessionRecord = serde_json::from_str(&raw).map_err(|err| {
            DecapodError::ValidationError(format!("Invalid seat session record: {err}"))
        })?;
        Ok(Some(record))
    }

    pub fn save(&self, record: &SeatSessionRecord) -> Result<(), DecapodError> {
        if record.expires_at_epoch <= record.issued_at_epoch
            || record.expires_at_epoch - record.issued_at_epoch > MAX_SEAT_SESSION_TTL_SECS
        {
            return Err(DecapodError::ValidationError(
                "SEAT_SESSION_TTL_EXCEEDED: non-interactive seat session must be short-lived"
                    .to_string(),
            ));
        }
        if let Some(parent) = self.file_path.parent() {
            ensure_private_dir(parent).map_err(DecapodError::IoError)?;
        }
        if let Ok(meta) = fs::symlink_metadata(&self.file_path)
            && meta.file_type().is_symlink()
        {
            return Err(DecapodError::ValidationError(
                "SEAT_SESSION_SYMLINK_FORBIDDEN: refusing to overwrite symlinked seat session file"
                    .to_string(),
            ));
        }

        let payload = serde_json::to_vec_pretty(record).map_err(|err| {
            DecapodError::ValidationError(format!("Failed to serialize seat session: {err}"))
        })?;
        let tmp_path = self.file_path.with_extension("json.tmp");
        let mut opts = OpenOptions::new();
        opts.create(true).write(true).truncate(true);
        #[cfg(unix)]
        opts.mode(0o600);
        let mut file = opts.open(&tmp_path).map_err(DecapodError::IoError)?;
        file.write_all(&payload).map_err(DecapodError::IoError)?;
        file.sync_all().map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
            .map_err(DecapodError::IoError)?;
        fs::rename(&tmp_path, &self.file_path).map_err(DecapodError::IoError)?;
        Ok(())
    }

    pub fn purge(&self) -> Result<bool, DecapodError> {
        match fs::symlink_metadata(&self.file_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(DecapodError::ValidationError(
                        "SEAT_SESSION_SYMLINK_FORBIDDEN: refusing to remove symlinked seat session file"
                            .to_string(),
                    ));
                }
                fs::remove_file(&self.file_path).map_err(DecapodError::IoError)?;
                Ok(true)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(DecapodError::IoError(err)),
        }
    }
}

/// Pluggable transport for admin-approved non-interactive cloud auth exchanges.
pub trait NonInteractiveAuthTransport {
    fn request_ssh_challenge(
        &self,
        request: &SshChallengeRequest,
    ) -> Result<SshChallenge, NonInteractiveAuthDiagnostic>;

    fn exchange_ssh_challenge(
        &self,
        response: &SshChallengeResponse,
    ) -> Result<SeatSessionGrant, NonInteractiveAuthDiagnostic>;

    fn refresh_seat_session(
        &self,
        record: &SeatSessionRecord,
    ) -> Result<SeatSessionGrant, NonInteractiveAuthDiagnostic>;

    fn revoke_seat_session(
        &self,
        record: &SeatSessionRecord,
    ) -> Result<(), NonInteractiveAuthDiagnostic>;
}

/// Complete non-interactive login orchestrator:
/// 1. Reuse an active, non-revoked, in-scope local seat session without browser interaction.
/// 2. Refresh an expired local seat session cleanly (preserving saved session on transient failure).
/// 3. Execute single-use SSH challenge-response bound to the enrolled Ed25519 DPoP device key.
#[allow(clippy::too_many_arguments)]
pub fn authenticate_noninteractive_with_transport<T: NonInteractiveAuthTransport>(
    store: &SeatSessionStore,
    device_store: &DeviceKeyStore,
    transport: &T,
    origin: &str,
    organization_id: &str,
    repository: &str,
    user_id: &str,
    ssh_private_key_path: &Path,
    now_epoch: i64,
) -> Result<SeatSessionSummary, NonInteractiveAuthDiagnostic> {
    if let Ok(Some(existing)) = store.load_readonly() {
        if existing.revoked {
            let _ = store.purge();
            return Err(NonInteractiveAuthDiagnostic::revoked(
                Some(organization_id),
                Some(repository),
                "Stored local seat session is marked revoked.",
            ));
        }
        if existing
            .organization_id
            .eq_ignore_ascii_case(organization_id)
            && existing.user_id == user_id
            && existing.is_valid_at(repository, now_epoch)
        {
            return Ok(existing.summary(now_epoch));
        }
        // Try refreshing expired session before initiating a fresh challenge.
        if existing
            .organization_id
            .eq_ignore_ascii_case(organization_id)
            && existing.user_id == user_id
            && !existing.refresh_token.trim().is_empty()
        {
            match transport.refresh_seat_session(&existing) {
                Ok(grant) => {
                    let rotated = SeatSessionRecord::from_grant(
                        origin,
                        repository,
                        grant,
                        existing.refresh_count.saturating_add(1),
                    );
                    store.save(&rotated).map_err(|err| {
                        NonInteractiveAuthDiagnostic::challenge_invalid(
                            Some(organization_id),
                            Some(repository),
                            &err.to_string(),
                        )
                    })?;
                    return Ok(rotated.summary(now_epoch));
                }
                Err(diag)
                    if diag.code == NonInteractiveAuthErrorCode::TransientTransportFailure =>
                {
                    // Preserve saved local seat session across transient network errors (never restart_required).
                    return Err(diag);
                }
                Err(diag)
                    if matches!(
                        diag.code,
                        NonInteractiveAuthErrorCode::Revoked
                            | NonInteractiveAuthErrorCode::ApprovalRequired
                            | NonInteractiveAuthErrorCode::ScopeDenied
                    ) =>
                {
                    let _ = store.purge();
                    return Err(diag);
                }
                Err(_) => {
                    // Expired refresh token: fall through to fresh SSH challenge-response.
                }
            }
        }
    }

    let device_key = device_store.load_or_create().map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;
    let device_jkt = device_key.jkt.clone();

    let pub_key_path = PathBuf::from(format!("{}.pub", ssh_private_key_path.display()));
    let pub_key = if pub_key_path.is_file() {
        fs::read_to_string(&pub_key_path).map_err(|err| {
            NonInteractiveAuthDiagnostic::challenge_invalid(
                Some(organization_id),
                Some(repository),
                &err.to_string(),
            )
        })?
    } else {
        let out = Command::new("ssh-keygen")
            .args(["-y", "-f"])
            .arg(ssh_private_key_path)
            .output()
            .map_err(|err| {
                NonInteractiveAuthDiagnostic::challenge_invalid(
                    Some(organization_id),
                    Some(repository),
                    &err.to_string(),
                )
            })?;
        if !out.status.success() {
            return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
                Some(organization_id),
                Some(repository),
                "Unable to derive SSH public key from private key path.",
            ));
        }
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    let fingerprint = ssh_public_key_fingerprint(&pub_key).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;

    let challenge = transport.request_ssh_challenge(&SshChallengeRequest {
        origin: origin.to_string(),
        organization_id: organization_id.to_string(),
        repository: repository.to_string(),
        user_id: user_id.to_string(),
        ssh_key_fingerprint: fingerprint,
        device_jkt: device_jkt.clone(),
    })?;
    challenge.validate_freshness(now_epoch)?;
    if challenge.device_jkt != device_jkt {
        return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(organization_id),
            Some(repository),
            "Server challenge device binding (jkt) does not match enrolled local device key.",
        ));
    }

    let signed = sign_ssh_challenge(&challenge, ssh_private_key_path).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;
    let grant = transport.exchange_ssh_challenge(&signed)?;
    if grant.device_jkt != device_jkt {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(organization_id),
            Some(repository),
            "Issued seat session is not bound to the local DPoP device key.",
        ));
    }
    if !grant
        .allowed_repositories
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(repository))
    {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(organization_id),
            Some(repository),
            "Issued seat session does not authorize the target repository.",
        ));
    }

    let record = SeatSessionRecord::from_grant(origin, repository, grant, 0);
    store.save(&record).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;
    Ok(record.summary(now_epoch))
}

/// Revoke an active seat session via transport and purge local secret material immediately.
pub fn revoke_noninteractive_session_with_transport<T: NonInteractiveAuthTransport>(
    store: &SeatSessionStore,
    transport: &T,
) -> Result<bool, NonInteractiveAuthDiagnostic> {
    let existing = store.load_readonly().map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(None, None, &err.to_string())
    })?;
    let Some(record) = existing else {
        return Ok(false);
    };
    let remote_res = transport.revoke_seat_session(&record);
    let _ = store.purge();
    remote_res?;
    Ok(true)
}

/// Inspect active local seat session read-only (zero writes, zero secret exposure).
pub fn inspect_seat_session_readonly(
    origin: &str,
    repository: &str,
    project_root: &Path,
) -> Result<Option<SeatSessionSummary>, DecapodError> {
    let store = SeatSessionStore::for_project(origin, repository, project_root)?;
    let now = now_unix_epoch();
    Ok(store.load_readonly()?.map(|record| record.summary(now)))
}

/// Read a bounded JSON `SeatSessionGrant` payload from stdin, ingest it into
/// private mode-`0600` local custody, and zeroize the raw input buffer before
/// returning.
pub fn ingest_approved_seat_token_from_stdin(
    origin: &str,
    repository: &str,
    project_root: &Path,
) -> Result<SeatSessionSummary, NonInteractiveAuthDiagnostic> {
    use std::io::Read;
    const MAX_SEAT_TOKEN_STDIN_BYTES: usize = 16 * 1024;
    let mut raw = Vec::new();
    std::io::stdin()
        .take((MAX_SEAT_TOKEN_STDIN_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|_| {
            NonInteractiveAuthDiagnostic::challenge_invalid(
                None,
                Some(repository),
                "Failed to read seat session token payload from stdin.",
            )
        })?;
    if raw.is_empty() || raw.len() > MAX_SEAT_TOKEN_STDIN_BYTES {
        crate::core::cloud_dpop::zeroize_bytes(&mut raw);
        return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
            None,
            Some(repository),
            "Seat session token payload on stdin must be non-empty and at most 16384 bytes.",
        ));
    }
    let result = match std::str::from_utf8(&raw) {
        Ok(text) => ingest_approved_seat_token_json(origin, repository, project_root, text),
        Err(_) => Err(NonInteractiveAuthDiagnostic::challenge_invalid(
            None,
            Some(repository),
            "Seat session token payload on stdin must be valid UTF-8 JSON.",
        )),
    };
    crate::core::cloud_dpop::zeroize_bytes(&mut raw);
    result
}

/// Ingest a pre-approved JSON `SeatSessionGrant` from stdin into private mode-`0600` local custody.
pub fn ingest_approved_seat_token_json(
    origin: &str,
    repository: &str,
    project_root: &Path,
    raw_json: &str,
) -> Result<SeatSessionSummary, NonInteractiveAuthDiagnostic> {
    let grant: SeatSessionGrant = serde_json::from_str(raw_json.trim()).map_err(|_| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            None,
            Some(repository),
            "Invalid seat session token JSON payload on stdin.",
        )
    })?;
    let now = now_unix_epoch();
    if grant.approval_id.trim().is_empty() {
        return Err(NonInteractiveAuthDiagnostic::approval_required(
            Some(&grant.organization_id),
            Some(repository),
            "Seat session token is missing required administrator approval_id.",
        ));
    }
    if now >= grant.expires_at_epoch {
        return Err(NonInteractiveAuthDiagnostic::expired(
            Some(&grant.organization_id),
            Some(repository),
            "Provided seat session token is already expired.",
        ));
    }
    if !grant
        .allowed_repositories
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(repository))
    {
        return Err(NonInteractiveAuthDiagnostic::scope_denied(
            Some(&grant.organization_id),
            Some(repository),
            "Provided seat session token does not authorize this repository.",
        ));
    }
    let store = SeatSessionStore::for_project(origin, repository, project_root).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(&grant.organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;
    let record = SeatSessionRecord::from_grant(origin, repository, grant, 0);
    store.save(&record).map_err(|err| {
        NonInteractiveAuthDiagnostic::challenge_invalid(
            Some(&record.organization_id),
            Some(repository),
            &err.to_string(),
        )
    })?;
    Ok(record.summary(now))
}

/// Resolve the default SSH private key for non-interactive cloud auth:
/// explicit `--ssh-key`, Git `user.signingkey`, or `~/.ssh/id_ed25519`.
pub fn resolve_default_ssh_key_path(
    explicit: Option<&Path>,
    project_root: &Path,
) -> Result<PathBuf, DecapodError> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    if let Ok(out) = Command::new("git")
        .current_dir(project_root)
        .args(["config", "--get", "user.signingkey"])
        .output()
        && out.status.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !raw.is_empty() && !raw.starts_with("key::") {
            let expanded = expand_tilde(&raw);
            if expanded.is_file() {
                return Ok(expanded);
            }
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let ed25519 = home.join(".ssh/id_ed25519");
        if ed25519.is_file() {
            return Ok(ed25519);
        }
    }
    Err(DecapodError::ValidationError(
        "No SSH private key found for non-interactive cloud auth; pass `--ssh-key <PATH>` or configure `git config user.signingkey`."
            .to_string(),
    ))
}

/// Bounded in-memory single-use challenge replay guard for verifiers and tests.
#[derive(Debug, Default)]
pub struct ChallengeReplayGuard {
    consumed_ids: BTreeSet<String>,
}

impl ChallengeReplayGuard {
    pub fn consume(&mut self, challenge_id: &str) -> Result<(), NonInteractiveAuthDiagnostic> {
        if !self.consumed_ids.insert(challenge_id.to_string()) {
            return Err(NonInteractiveAuthDiagnostic::challenge_invalid(
                None,
                None,
                "Single-use SSH challenge has already been consumed (replay denied).",
            ));
        }
        Ok(())
    }
}

pub fn now_unix_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_seat_session_dir() -> Result<PathBuf, DecapodError> {
    if let Ok(override_dir) = std::env::var(SEAT_SESSION_DIR_ENV) {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg_data.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed).join("decapod/cloud-seat-sessions"));
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| {
        DecapodError::ValidationError(
            "HOME or XDG_DATA_HOME must be set to store private seat sessions".to_string(),
        )
    })?;
    Ok(home.join(".local/share/decapod/cloud-seat-sessions"))
}

fn scope_digest(origin: &str, repository: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(origin.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b"\0");
    hasher.update(repository.trim().to_ascii_lowercase().as_bytes());
    format!("{:x}", hasher.finalize())[..24].to_string()
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

fn canonicalize_with_tail(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            tail.push(name.to_os_string());
        } else {
            break;
        }
        if !existing.pop() {
            break;
        }
    }
    let mut resolved = existing.canonicalize().unwrap_or(existing);
    for component in tail.into_iter().rev() {
        resolved.push(component);
    }
    resolved
}
