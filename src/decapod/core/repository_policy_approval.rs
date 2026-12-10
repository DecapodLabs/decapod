//! Independent approval carriers for an exact repository-readiness transition.
//!
//! Enforces strict 5-way separation between requesting agent, executing principal,
//! independently authenticated human decision maker, exact decision subject
//! (`scope`, `repo`, `base_sha`, `head_sha`, `tree_oid`, `transition_id`), and
//! resulting effect (#2294).
use super::invalid;
use crate::core::bounded_process::{BoundedCommand, CONTROL_TIMEOUT};
use crate::core::error::DecapodError;
use crate::core::readiness_profile::PlanningFailure;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

const SIGNERS_PATH: &str = ".decapod/repository-policy-signers.json";
const SIGNERS_SCHEMA: &str = "decapod.repository-policy-signers.v1";
const APPROVAL_SCHEMA: &str = "decapod.repository-policy-approval.v1";
const MAX_APPROVAL_SECONDS: i64 = 86_400;
const DEFAULT_GITHUB_PR_APPROVAL_SECONDS: i64 = 3_600;
pub(super) const SIGNED_APPROVAL_ENV: &str = "DECAPOD_REPO_TRANSITION_APPROVAL";
pub(super) const CLOUD_DECISION_ENV: &str = "DECAPOD_REPO_TRANSITION_DECISION_ID";

/// Verified metadata extracted fail-closed from an independently authenticated
/// human decision receipt (Ed25519 signature, live GitHub PR review, or Cloud decision).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerifiedReceiptDetails {
    pub human_decision_maker: String,
    pub authority_basis: String,
    pub repo: String,
    pub base_sha: String,
    pub head_sha: String,
    pub tree_oid: String,
    pub transition_id: String,
    pub scope: String,
    pub issued_at_epoch: i64,
    pub expires_at_epoch: i64,
    pub receipt_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_envelope_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_pr_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_review_id: Option<u64>,
}

/// Canonical disposition for a sender-bound Decapod Cloud consent request (#2322).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloudConsentStatus {
    Pending,
    Authorized,
    Denied,
    Expired,
    Superseded,
    Uncertain,
}

impl CloudConsentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Authorized => "authorized",
            Self::Denied => "denied",
            Self::Expired => "expired",
            Self::Superseded => "superseded",
            Self::Uncertain => "uncertain",
        }
    }
}

/// Structured output of an agent-initiated Cloud consent request (`request_exception`).
/// Carries no grant; returns a bounded confirmation link and a stable operation identifier
/// (`request_id` / `operation_id`) that can reconcile a lost response (#2322).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CloudConsentRequestResult {
    pub schema: String,
    pub status: CloudConsentStatus,
    pub request_id: String,
    pub operation_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    pub capability: String,
    pub obligation_id: String,
    pub scope: String,
    pub transition_id: String,
    pub base_commit: String,
    pub candidate_commit: String,
    pub affected_commit: String,
    pub tree_oid: String,
    pub rationale: String,
    pub consequences: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub reused_existing: bool,
    pub grant_carried: bool,
    pub reconcilable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub next_action: String,
}

/// Structured output of a sender-bound Cloud consent readback (`poll_request` +
/// independent live provider-authority verification). Never self-authorizes (#2322).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CloudConsentPollResult {
    pub schema: String,
    pub status: CloudConsentStatus,
    pub request_id: String,
    pub operation_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    pub capability: String,
    pub obligation_id: String,
    pub scope: String,
    pub transition_id: String,
    pub base_commit: String,
    pub candidate_commit: String,
    pub affected_commit: String,
    pub tree_oid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_decision_maker: Option<String>,
    pub live_valid: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denial_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<String>,
    pub grant_carried: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub next_action: String,
}

/// Resolved exact Git subject for a policy transition in a checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTransitionSubject {
    pub repo: String,
    pub base_sha: String,
    pub head_sha: String,
    pub tree_oid: String,
    pub transition_id: String,
}

pub(crate) struct ApprovalInput {
    pub(super) ci_local: bool,
    pub(super) signed: Option<std::ffi::OsString>,
    pub(super) cloud_decision: Option<std::ffi::OsString>,
    pub(crate) ci_target: Option<String>,
}

impl ApprovalInput {
    pub(crate) fn from_environment(ci_local: bool) -> Self {
        Self {
            ci_local,
            signed: std::env::var_os(SIGNED_APPROVAL_ENV),
            cloud_decision: std::env::var_os(CLOUD_DECISION_ENV),
            ci_target: ["GITHUB_BASE_REF", "BUILDKITE_PULL_REQUEST_BASE_BRANCH"]
                .into_iter()
                .filter_map(|key| std::env::var(key).ok())
                .find(|value| !value.is_empty()),
        }
    }

    #[cfg(test)]
    pub(crate) fn ci_with_signature(signed: String) -> Self {
        Self {
            ci_local: true,
            signed: Some(signed.into()),
            cloud_decision: None,
            ci_target: Some("main".into()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Signers {
    schema: String,
    #[serde(default)]
    keys: BTreeMap<String, String>,
    #[serde(default)]
    #[allow(dead_code)]
    webauthn_keys: BTreeMap<String, crate::core::local_approval::WebAuthnSignerKey>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignedApproval {
    schema: String,
    key_id: String,
    transition_id: String,
    issued_at: i64,
    expires_at: i64,
    signature: String,
}

fn decode_hex<const N: usize>(value: &str) -> Option<[u8; N]> {
    if value.len() != N * 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = [0; N];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(bytes)
}

fn verify_signed_approval_record(
    keys: &[u8],
    envelope: &[u8],
    expected_id: &str,
    now: i64,
) -> Option<SignedApproval> {
    use ring::signature::{ED25519, UnparsedPublicKey};

    if keys.len() > 16 * 1024 || envelope.len() > 4096 {
        return None;
    }
    let signers = serde_json::from_slice::<Signers>(keys).ok()?;
    let approval = serde_json::from_slice::<SignedApproval>(envelope).ok()?;
    if signers.schema != SIGNERS_SCHEMA
        || approval.schema != APPROVAL_SCHEMA
        || approval.transition_id != expected_id
        || approval.issued_at > now
        || approval.expires_at <= now
        || approval.expires_at.saturating_sub(approval.issued_at) > MAX_APPROVAL_SECONDS
        || approval.key_id.is_empty()
        || approval.key_id.len() > 64
        || !approval
            .key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let key = signers
        .keys
        .get(&approval.key_id)
        .and_then(|key| decode_hex::<32>(key))?;
    let signature = decode_hex::<64>(&approval.signature)?;
    let message = serde_json::to_vec(&(
        APPROVAL_SCHEMA,
        &approval.key_id,
        &approval.transition_id,
        approval.issued_at,
        approval.expires_at,
    ))
    .ok()?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&message, &signature)
        .ok()?;
    Some(approval)
}

fn signed_approval_is_live(keys: &[u8], envelope: &[u8], expected_id: &str, now: i64) -> bool {
    verify_signed_approval_record(keys, envelope, expected_id, now).is_some()
}

/// Resolve the machine-local maintainer signer trust store path
/// (`$XDG_CONFIG_HOME/decapod/maintainer-signers.json` or `~/.config/decapod/maintainer-signers.json`).
pub(crate) fn local_maintainer_signers_path() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("decapod/maintainer-signers.json"));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".config/decapod/maintainer-signers.json"))
}

fn read_bounded_regular_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, DecapodError> {
    let meta = std::fs::symlink_metadata(path).map_err(DecapodError::IoError)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(DecapodError::ValidationError(format!(
            "POLICY_APPROVAL_UNSAFE_FILE: '{}' must be a regular non-symlink file",
            path.display()
        )));
    }
    if meta.len() > max_bytes {
        return Err(DecapodError::ValidationError(format!(
            "POLICY_APPROVAL_FILE_TOO_LARGE: '{}' exceeds {max_bytes} bytes",
            path.display()
        )));
    }
    std::fs::read(path).map_err(DecapodError::IoError)
}

/// Check whether the protected base commit pins repository policy signers.
pub(crate) fn has_repo_pinned_signers(root: &Path, base: &str) -> bool {
    git_object(root, &["show", &format!("{base}:{SIGNERS_PATH}")]).is_ok()
}

/// Load trusted Ed25519 and WebAuthn maintainer signer keys.
///
/// 1. Always checks `{base}:.decapod/repository-policy-signers.json` on the protected
///    base commit first. When present, only those pinned repository signers are trusted.
/// 2. In non-`ci_local` mode only, if the repository does not pin signers on base,
///    falls back to the machine-local maintainer signer trust store
///    (`~/.config/decapod/maintainer-signers.json`), enabling local/solo repos to
///    use Ed25519 or WebAuthn (`ES256`, `UV=1`) receipts without needing Cloud.
pub(crate) fn load_trusted_signers(
    root: &Path,
    base: &str,
    ci_local: bool,
) -> Result<Vec<u8>, PlanningFailure> {
    if let Ok(keys) = git_object(root, &["show", &format!("{base}:{SIGNERS_PATH}")]) {
        return Ok(keys);
    }
    if !ci_local
        && let Some(local_path) = local_maintainer_signers_path()
        && local_path.exists()
    {
        return read_bounded_regular_file(&local_path, 32 * 1024).map_err(|e| {
            invalid(format!(
                "POLICY_APPROVAL_SIGNERS_INVALID: local maintainer signers unavailable: {e}"
            ))
        });
    }
    Err(invalid(
        "POLICY_APPROVAL_SIGNERS_UNAVAILABLE: no trusted maintainer signers found in protected base .decapod/repository-policy-signers.json or local maintainer-signers.json",
    ))
}

pub(crate) fn git_object(root: &Path, args: &[&str]) -> Result<Vec<u8>, PlanningFailure> {
    let git = crate::readiness_installed_tool(root, "git")
        .map_err(|_| invalid("POLICY_APPROVAL_GIT_UNAVAILABLE: trusted Git is required"))?;
    let mut command = Command::new(git);
    command
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_NAMESPACE")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env("GIT_CONFIG_COUNT", "0")
        .arg("--no-replace-objects")
        .args(args);
    let output = command.bounded_output(CONTROL_TIMEOUT).map_err(|_| {
        invalid("POLICY_APPROVAL_GIT_UNAVAILABLE: could not inspect the exact Git subject")
    })?;
    if !output.status.success() {
        return Err(invalid(
            "POLICY_APPROVAL_GIT_UNAVAILABLE: could not inspect the exact Git subject",
        ));
    }
    Ok(output.stdout)
}

pub(crate) fn git_rev_text(root: &Path, args: &[&str]) -> Result<String, DecapodError> {
    let bytes = git_object(root, args).map_err(|e| {
        DecapodError::ValidationError(format!("POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE: {e}"))
    })?;
    String::from_utf8(bytes)
        .map(|text| text.trim().to_owned())
        .map_err(|_| {
            DecapodError::ValidationError(
                "POLICY_APPROVAL_GIT_SUBJECT_INVALID: non-UTF-8 git output".into(),
            )
        })
}

pub(super) fn verify_signed(
    root: &Path,
    base: &str,
    transition_id: &str,
    envelope: &[u8],
    ci_local: bool,
) -> Result<bool, PlanningFailure> {
    let keys = load_trusted_signers(root, base, ci_local)?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    if crate::core::local_approval::is_webauthn_approval_envelope(envelope) {
        return Ok(
            crate::core::local_approval::verify_webauthn_approval_record(
                &keys,
                envelope,
                transition_id,
                None,
                now,
            )
            .is_some(),
        );
    }
    Ok(signed_approval_is_live(&keys, envelope, transition_id, now))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn verify_signed_webauthn_subject(
    root: &Path,
    base: &str,
    head: &str,
    tree_oid: &str,
    scope: &str,
    transition_id: &str,
    envelope: &[u8],
    ci_local: bool,
) -> Result<bool, PlanningFailure> {
    let keys = load_trusted_signers(root, base, ci_local)?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    Ok(
        crate::core::local_approval::verify_webauthn_approval_record(
            &keys,
            envelope,
            transition_id,
            Some((scope, base, head, tree_oid)),
            now,
        )
        .is_some(),
    )
}

fn resolve_repo_label(root: &Path) -> String {
    if let Ok(identity) = crate::core::repo_identity::resolve_repository_identity(root) {
        return identity.canonical_name;
    }
    if let Ok(url) = git_rev_text(root, &["remote", "get-url", "origin"])
        && let Some(slug) = parse_github_repo_slug(&url)
    {
        return slug;
    }
    root.file_name()
        .map(|n| format!("local:{}", n.to_string_lossy()))
        .unwrap_or_else(|| "local:repository".to_string())
}

pub(crate) fn parse_github_repo_slug(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim().trim_end_matches(".git");
    let rest = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))?;
    let mut parts = rest.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    if !owner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || !repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

/// Resolve the exact `(repo, base_sha, head_sha, tree_oid, transition_id)` for
/// the current checkout. If `explicit_transition_id` is supplied, validates that
/// it matches the exact computed transition ID (for `repo.pr-readiness.v1`).
pub(crate) fn resolve_current_transition_subject(
    root: &Path,
    scope: &str,
    explicit_transition_id: Option<&str>,
) -> Result<ResolvedTransitionSubject, DecapodError> {
    let branch = crate::core::workspace::resolve_base_branch(root, None);
    let base_ref = crate::core::workspace::base_ref_for_branch(root, &branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "POLICY_APPROVAL_BASE_UNAVAILABLE: could not resolve accepted base ref for branch '{branch}'"
        ))
    })?;
    let base_sha = git_rev_text(
        root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )?;
    let head_sha = git_rev_text(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
    let tree_oid = git_rev_text(
        root,
        &["rev-parse", "--verify", &format!("{head_sha}^{{tree}}")],
    )?;
    let repo = resolve_repo_label(root);

    let transition_id = if scope == super::POLICY_TRANSITION_SCOPE {
        let accepted = git_object(root, &["show", &format!("{base_sha}:.decapod/config.toml")])
            .map_err(|_| {
                DecapodError::ValidationError(
                    "POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE: missing accepted .decapod/config.toml on base".into(),
                )
            })?;
        let candidate = std::fs::read(root.join(".decapod/config.toml")).map_err(|_| {
            DecapodError::ValidationError(
                "POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE: missing candidate .decapod/config.toml"
                    .into(),
            )
        })?;
        let computed = super::transition_id_from_config(&base_sha, &head_sha, &accepted, &candidate)
            .map_err(|e| {
                DecapodError::ValidationError(format!(
                    "POLICY_APPROVAL_INVALID_SUBJECT: cannot derive exact transition_id from base/candidate config: {e}"
                ))
            })?;
        if let Some(explicit) = explicit_transition_id {
            let norm = explicit.trim().to_ascii_lowercase();
            if norm != computed {
                return Err(DecapodError::ValidationError(format!(
                    "POLICY_APPROVAL_TRANSITION_MISMATCH: supplied transition_id '{norm}' does not match current candidate transition_id '{computed}' (base={base_sha}, head={head_sha})"
                )));
            }
        }
        computed
    } else {
        let explicit = explicit_transition_id.ok_or_else(|| {
            DecapodError::ValidationError(format!(
                "POLICY_APPROVAL_TRANSITION_ID_REQUIRED: --transition-id is required for scope '{scope}'"
            ))
        })?;
        let norm = explicit.trim().to_ascii_lowercase();
        if decode_hex::<32>(&norm).is_none() {
            return Err(DecapodError::ValidationError(
                "POLICY_TRANSITION_ID_INVALID: transition_id must be a 64-hex-character SHA-256 digest".into(),
            ));
        }
        norm
    };

    Ok(ResolvedTransitionSubject {
        repo,
        base_sha,
        head_sha,
        tree_oid,
        transition_id,
    })
}

/// Load a signed receipt from either inline JSON or a regular file path, verify it
/// fail-closed against trusted signers, and return verified receipt details.
pub(crate) fn verify_signed_receipt_input(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    receipt_arg: &str,
    ci_local: bool,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    let trimmed = receipt_arg.trim();
    let envelope_bytes = if trimmed.starts_with('{') {
        if trimmed.len() > 16 * 1024 {
            return Err(DecapodError::ValidationError(
                "POLICY_APPROVAL_ENVELOPE_INVALID: signed receipt exceeds 16384 bytes".into(),
            ));
        }
        trimmed.as_bytes().to_vec()
    } else {
        read_bounded_regular_file(Path::new(trimmed), 16 * 1024)?
    };
    let envelope_str = String::from_utf8(envelope_bytes.clone()).map_err(|_| {
        DecapodError::ValidationError(
            "POLICY_APPROVAL_ENVELOPE_INVALID: signed receipt must be valid UTF-8 JSON".into(),
        )
    })?;
    let keys = load_trusted_signers(root, &subject.base_sha, ci_local)
        .map_err(|e| DecapodError::ValidationError(format!("{e}")))?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    if crate::core::local_approval::is_webauthn_approval_envelope(&envelope_bytes) {
        let Some((approval, _sign_count)) =
            crate::core::local_approval::verify_webauthn_approval_record(
                &keys,
                &envelope_bytes,
                &subject.transition_id,
                Some((
                    scope,
                    &subject.base_sha,
                    &subject.head_sha,
                    &subject.tree_oid,
                )),
                now,
            )
        else {
            return Err(DecapodError::ValidationError(
                "POLICY_APPROVAL_RECEIPT_INVALID: WebAuthn receipt failed cryptographic verification, UV=1/UP=1 check, trust-store check, expiry check, or exact subject binding".into(),
            ));
        };
        return crate::core::local_approval::verified_receipt_from_webauthn(
            subject,
            scope,
            &approval,
            &envelope_bytes,
        );
    }
    let Some(approval) =
        verify_signed_approval_record(&keys, &envelope_bytes, &subject.transition_id, now)
    else {
        return Err(DecapodError::ValidationError(
            "POLICY_APPROVAL_RECEIPT_INVALID: Ed25519 receipt failed cryptographic verification, trust-store check, expiry check, or exact transition_id binding".into(),
        ));
    };
    let receipt_digest = format!("sha256:{:x}", Sha256::digest(&envelope_bytes));
    Ok(VerifiedReceiptDetails {
        human_decision_maker: format!("ed25519:{}", approval.key_id),
        authority_basis: "ed25519_signed_receipt".to_string(),
        repo: subject.repo.clone(),
        base_sha: subject.base_sha.clone(),
        head_sha: subject.head_sha.clone(),
        tree_oid: subject.tree_oid.clone(),
        transition_id: subject.transition_id.clone(),
        scope: scope.to_string(),
        issued_at_epoch: approval.issued_at,
        expires_at_epoch: approval.expires_at,
        receipt_digest,
        signed_envelope_json: Some(envelope_str),
        cloud_decision_id: None,
        github_pr_number: None,
        github_review_id: None,
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct GitHubPrRef {
    pub(crate) sha: String,
    #[serde(default)]
    pub(crate) repo: Option<GitHubPrRepo>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GitHubPrRepo {
    pub(crate) full_name: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GitHubPullRequestPayload {
    pub(crate) number: u64,
    pub(crate) state: String,
    pub(crate) head: GitHubPrRef,
    pub(crate) base: GitHubPrRef,
    pub(crate) user: Option<GitHubReviewUser>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitHubReviewUser {
    pub(crate) id: u64,
    pub(crate) login: String,
    #[serde(default, rename = "type")]
    pub(crate) user_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitHubPullReviewPayload {
    pub(crate) id: u64,
    pub(crate) state: String,
    #[serde(default)]
    pub(crate) commit_id: Option<String>,
    #[serde(default)]
    pub(crate) body: Option<String>,
    pub(crate) user: Option<GitHubReviewUser>,
    pub(crate) submitted_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubCollaboratorPermissionPayload {
    permission: String,
    user: GitHubReviewUser,
}

fn is_maintainer_github_permission(permission: &str) -> bool {
    matches!(
        permission.trim().to_ascii_lowercase().as_str(),
        "admin" | "maintain" | "write"
    )
}

/// Pure, fail-closed verifier for a GitHub PR review decision receipt (#2294).
///
/// Requires:
/// - exact PR number, open state, matching `base.repo.full_name` (`slug`),
///   exact `base.sha == subject.base_sha`, exact `head.sha == subject.head_sha`;
/// - a live (latest non-commented state per human reviewer is `APPROVED`, not
///   dismissed or superseded by `CHANGES_REQUESTED`), non-bot reviewer;
/// - `review.commit_id == subject.head_sha` (no stale commit approvals);
/// - review body explicitly references the exact 64-hex `subject.transition_id`;
/// - an independently authenticated reviewer with repository write authority;
/// - a live submission time and a complete, bounded review inventory.
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_github_pr_review_payload<F>(
    slug: &str,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    pr_number: u64,
    pr: &GitHubPullRequestPayload,
    reviews: &[GitHubPullReviewPayload],
    authenticated_user_id: u64,
    expected_review_id: Option<u64>,
    mut fetch_permission: F,
    now: i64,
) -> Result<VerifiedReceiptDetails, DecapodError>
where
    F: FnMut(u64, &str) -> Result<String, DecapodError>,
{
    if pr_number == 0 || pr.number != pr_number {
        return Err(DecapodError::ValidationError(
            "GITHUB_PR_APPROVAL_INVALID: PR number mismatch".into(),
        ));
    }
    if !pr.state.eq_ignore_ascii_case("open") {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_INVALID: PR #{pr_number} must be open (observed state='{}')",
            pr.state
        )));
    }
    if !pr
        .base
        .repo
        .as_ref()
        .is_some_and(|r| r.full_name.eq_ignore_ascii_case(slug))
    {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_INVALID: PR #{pr_number} base repository does not match '{slug}'"
        )));
    }
    if !pr.base.sha.eq_ignore_ascii_case(&subject.base_sha) {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_BASE_MISMATCH: PR #{pr_number} base.sha '{}' != accepted base '{}'",
            pr.base.sha, subject.base_sha
        )));
    }
    if !pr.head.sha.eq_ignore_ascii_case(&subject.head_sha) {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_HEAD_MISMATCH: PR #{pr_number} head.sha '{}' != candidate head '{}'",
            pr.head.sha, subject.head_sha
        )));
    }

    let author_id = pr.user.as_ref().map(|author| author.id).unwrap_or_default();
    if authenticated_user_id == 0 || author_id == 0 {
        return Err(DecapodError::ValidationError(
            "GITHUB_PR_APPROVAL_IDENTITY_UNAVAILABLE: PR author and authenticated GitHub reader are required".into(),
        ));
    }
    // GitHub lists reviews chronologically. A later decisive state supersedes the
    // earlier review by the same account even when the login has changed.
    let mut latest_decisive_by_reviewer: BTreeMap<u64, &GitHubPullReviewPayload> = BTreeMap::new();
    for review in reviews {
        let Some(user) = review.user.as_ref() else {
            continue;
        };
        let login = user.login.trim();
        if user.id == 0
            || user.id == authenticated_user_id
            || user.id == author_id
            || login.is_empty()
            || user.user_type.as_deref() != Some("User")
        {
            continue;
        }
        let state_upper = review.state.trim().to_ascii_uppercase();
        if !matches!(state_upper.as_str(), "COMMENTED" | "PENDING") {
            latest_decisive_by_reviewer.insert(user.id, review);
        }
    }

    let expected_tid_lower = subject.transition_id.to_ascii_lowercase();
    for (reviewer_id, review) in latest_decisive_by_reviewer {
        if !review.state.eq_ignore_ascii_case("APPROVED")
            || review.id == 0
            || expected_review_id.is_some_and(|id| id != review.id)
        {
            continue;
        }
        let Some(issued_at) = review
            .submitted_at
            .as_deref()
            .and_then(|timestamp| crate::core::time::parse_rfc3339(timestamp).ok())
            .map(|timestamp| timestamp.unix_timestamp())
        else {
            continue;
        };
        let expires_at = issued_at.saturating_add(DEFAULT_GITHUB_PR_APPROVAL_SECONDS);
        if issued_at > now || expires_at <= now {
            continue;
        }
        let Some(commit_id) = review.commit_id.as_deref() else {
            continue;
        };
        if !commit_id.eq_ignore_ascii_case(&subject.head_sha) {
            continue;
        }
        let body_lower = review
            .body
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !body_lower.contains(&expected_tid_lower) {
            continue;
        }
        let login = review
            .user
            .as_ref()
            .map(|u| u.login.trim())
            .unwrap_or_default();
        if login.is_empty() {
            continue;
        }
        let permission = fetch_permission(reviewer_id, login)?;
        if !is_maintainer_github_permission(&permission) {
            continue;
        }
        let perm_upper = permission.trim().to_ascii_uppercase();
        let canonical_proof = serde_json::to_vec(&(
            "decapod.github-pr-transition-approval.v1",
            slug.to_ascii_lowercase(),
            pr_number,
            review.id,
            reviewer_id,
            issued_at,
            &perm_upper,
            &subject.base_sha,
            &subject.head_sha,
            &subject.tree_oid,
            &subject.transition_id,
        ))
        .map_err(|e| DecapodError::ValidationError(format!("serialization error: {e}")))?;
        let receipt_digest = format!("sha256:{:x}", Sha256::digest(&canonical_proof));
        return Ok(VerifiedReceiptDetails {
            human_decision_maker: format!("github:{login}({perm_upper})"),
            authority_basis: "github_pr_review".to_string(),
            repo: slug.to_string(),
            base_sha: subject.base_sha.clone(),
            head_sha: subject.head_sha.clone(),
            tree_oid: subject.tree_oid.clone(),
            transition_id: subject.transition_id.clone(),
            scope: scope.to_string(),
            issued_at_epoch: issued_at,
            expires_at_epoch: expires_at,
            receipt_digest,
            signed_envelope_json: None,
            cloud_decision_id: None,
            github_pr_number: Some(pr_number),
            github_review_id: Some(review.id),
        });
    }

    Err(DecapodError::ValidationError(format!(
        "GITHUB_PR_APPROVAL_NOT_FOUND: PR #{pr_number} has no live non-dismissed maintainer (ADMIN/MAINTAIN/WRITE) APPROVED review on exact commit '{}' referencing transition_id '{}'",
        subject.head_sha, subject.transition_id
    )))
}

fn gh_api_json<T: serde::de::DeserializeOwned>(
    root: &Path,
    endpoint: &str,
    flags: &[&str],
) -> Result<T, DecapodError> {
    let gh = crate::readiness_installed_tool(root, "gh").map_err(|_| {
        DecapodError::ValidationError(
            "GITHUB_PR_APPROVAL_GH_UNAVAILABLE: trusted GitHub CLI (`gh`) is required".into(),
        )
    })?;
    let url = format!("https://api.github.com/{endpoint}");
    crate::core::trust_egress::validate_egress_url(&url, &[]).map_err(|e| {
        DecapodError::ValidationError(format!("GITHUB_PR_APPROVAL_EGRESS_DENIED: {e}"))
    })?;
    let mut cmd = Command::new(gh);
    cmd.current_dir(root)
        .args([
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            endpoint,
        ])
        .args(flags);
    let output = cmd
        .bounded_output(CONTROL_TIMEOUT)
        .map_err(|e| DecapodError::ValidationError(format!("GITHUB_PR_APPROVAL_GH_FAILED: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_API_ERROR: gh api '{endpoint}' failed: {}",
            stderr.trim()
        )));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| {
        DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_API_INVALID: invalid JSON from '{endpoint}': {e}"
        ))
    })
}

/// Live GitHub PR review verifier backed by authenticated `gh api` calls.
pub(crate) fn verify_github_pr_review(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    pr_number: u64,
    expected_review_id: Option<u64>,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    let remote_url = git_rev_text(root, &["remote", "get-url", "origin"])?;
    let slug = parse_github_repo_slug(&remote_url).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "GITHUB_PR_APPROVAL_REPO_UNSUPPORTED: origin remote '{remote_url}' is not a canonical github.com repository"
        ))
    })?;
    if !subject.repo.eq_ignore_ascii_case(&slug) {
        return Err(DecapodError::ValidationError(
            "GITHUB_PR_APPROVAL_REPO_MISMATCH: recorded decision belongs to another repository"
                .into(),
        ));
    }
    let authenticated_user: GitHubReviewUser = gh_api_json(root, "user", &[])?;
    let pr: GitHubPullRequestPayload =
        gh_api_json(root, &format!("repos/{slug}/pulls/{pr_number}"), &[])?;
    let pages: Vec<Vec<GitHubPullReviewPayload>> = gh_api_json(
        root,
        &format!("repos/{slug}/pulls/{pr_number}/reviews?per_page=100"),
        &["--paginate", "--slurp"],
    )?;
    let reviews: Vec<_> = pages.into_iter().flatten().collect();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    verify_github_pr_review_payload(
        &slug,
        subject,
        scope,
        pr_number,
        &pr,
        &reviews,
        authenticated_user.id,
        expected_review_id,
        |reviewer_id, login| {
            let payload: GitHubCollaboratorPermissionPayload = gh_api_json(
                root,
                &format!("repos/{slug}/collaborators/{login}/permission"),
                &[],
            )?;
            if payload.user.id != reviewer_id {
                return Err(DecapodError::ValidationError(
                    "GITHUB_PR_APPROVAL_IDENTITY_CHANGED: repository permission belongs to another account".into(),
                ));
            }
            Ok(payload.permission)
        },
        now,
    )
}

pub(super) fn cloud_backend(root: &Path, base: &str) -> Result<bool, PlanningFailure> {
    #[derive(Deserialize, Default)]
    struct BackendConfig {
        #[serde(default)]
        repo: crate::cli::RepoContext,
    }
    let read = |bytes: &[u8]| -> Result<bool, PlanningFailure> {
        let text = std::str::from_utf8(bytes).map_err(|_| {
            invalid("POLICY_APPROVAL_CONFIG_INVALID: expected UTF-8 project policy")
        })?;
        let config: BackendConfig = toml::from_str(text).map_err(|_| {
            invalid("POLICY_APPROVAL_CONFIG_INVALID: could not read repository backend")
        })?;
        Ok(config.repo.effective_backend().is_cloud())
    };
    if read(&git_object(
        root,
        &["show", &format!("{base}:.decapod/config.toml")],
    )?)? {
        return Ok(true);
    }
    let candidate = std::fs::read(root.join(".decapod/config.toml"))
        .map_err(|_| invalid("POLICY_APPROVAL_CONFIG_INVALID: missing candidate configuration"))?;
    read(&candidate)
}

#[cfg(feature = "supabase-cloud")]
mod cloud {
    use super::*;
    use dactyl_db::{
        AdapterErrorKind, CloudResponseMetadata, OperationKind, ResourceBudget, ServiceOutcomeClass,
    };
    use serde_json::{Value, json};

    const GOVERNANCE_RPC: &str = "propodus_governance_v1";
    const GOVERNANCE_AGENT_RPC: &str = "propodus_governance_agent_v1";
    const CAPABILITY: &str = "governance.exception.authorize";
    const CLOUD_CONSENT_REQUEST_SCHEMA: &str = "decapod.cloud-consent-request.v1";
    const CLOUD_CONSENT_POLL_SCHEMA: &str = "decapod.cloud-consent-poll.v1";
    const MAX_CONSENT_URL_BYTES: usize = 2048;
    const MAX_RATIONALE_BYTES: usize = 512;
    const MAX_CONSEQUENCES_BYTES: usize = 1024;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct ResolvedCloudDecision {
        pub(super) decision_id: String,
        pub(super) authority_basis: String,
        pub(super) human_decision_maker: String,
        pub(super) expires_at_epoch: i64,
    }

    pub(super) enum LiveDecisionLookup {
        Found(String, ResolvedCloudDecision),
        NotFound,
        Uncertain(String),
    }

    enum ControlCallError {
        Uncertain(String),
        NotFound(String),
        Conflict(String),
        Denied(String),
        Invalid(String),
    }

    struct Subject<'a> {
        base: &'a str,
        head: &'a str,
        tree: String,
        scope: String,
        transition_id: String,
        obligation: String,
    }

    impl<'a> Subject<'a> {
        fn new(
            root: &Path,
            base: &'a str,
            head: &'a str,
            transition_id: &str,
        ) -> Result<Self, DecapodError> {
            Self::for_scope(
                root,
                base,
                head,
                super::super::POLICY_TRANSITION_SCOPE,
                transition_id,
            )
        }

        fn for_scope(
            root: &Path,
            base: &'a str,
            head: &'a str,
            scope: &str,
            transition_id: &str,
        ) -> Result<Self, DecapodError> {
            let scope = scope.trim();
            if scope.is_empty()
                || decode_hex::<20>(base).is_none()
                || decode_hex::<20>(head).is_none()
                || decode_hex::<32>(transition_id).is_none()
            {
                return Err(error("CLOUD_POLICY_APPROVAL_INVALID_SUBJECT"));
            }
            let tree = git_text(
                root,
                &["rev-parse", "--verify", &format!("{head}^{{tree}}")],
            )?;
            let normalized_tid = transition_id.to_ascii_lowercase();
            Ok(Self {
                base,
                head,
                tree,
                scope: scope.to_string(),
                obligation: format!("{scope}:{normalized_tid}"),
                transition_id: normalized_tid,
            })
        }

        fn request(&self, action: &str, project: &str, decision: &str) -> Value {
            json!({
                "version": 1,
                "action": action,
                "project_id": project,
                "decision_id": decision,
                "capability": CAPABILITY,
                "obligation_id": self.obligation,
                "base_commit": self.base,
                "candidate_commit": self.head,
                "affected_commit": self.head,
                "tree_oid": self.tree
            })
        }

        fn resolve_live_request(&self, project: &str) -> Value {
            json!({
                "version": 1,
                "action": "resolve_live_decision",
                "project_id": project,
                "capability": CAPABILITY,
                "obligation_id": self.obligation,
                "base_commit": self.base,
                "candidate_commit": self.head,
                "affected_commit": self.head,
                "tree_oid": self.tree
            })
        }

        fn consent_request_payload(
            &self,
            project: &str,
            request_id: &str,
            rationale: &str,
            consequences: &str,
            expires_in_seconds: u64,
        ) -> Value {
            json!({
                "version": 1,
                "action": "request_exception",
                "project_id": project,
                "capability": CAPABILITY,
                "request_id": request_id,
                "obligation_id": self.obligation,
                "base_commit": self.base,
                "candidate_commit": self.head,
                "affected_commit": self.head,
                "tree_oid": self.tree,
                "rationale": rationale,
                "consequences": consequences,
                "expires_in_seconds": expires_in_seconds
            })
        }

        fn poll_request_payload(project: &str, request_id: &str) -> Value {
            json!({
                "version": 1,
                "action": "poll_request",
                "project_id": project,
                "request_id": request_id
            })
        }

        fn matches_subject(&self, response: &Value, project: &str) -> bool {
            response["version"] == 1
                && response["project_id"] == project
                && response["capability"] == CAPABILITY
                && response["obligation_id"] == self.obligation
                && response["base_commit"] == self.base
                && response["candidate_commit"] == self.head
                && response["affected_commit"] == self.head
                && response["tree_oid"] == self.tree
        }

        fn matches_decision(&self, response: &Value, project: &str, decision: &str) -> bool {
            self.matches_subject(response, project) && response["decision_id"] == decision
        }

        fn matches_embedded_decision(&self, decision: &Value, expected_decision_id: &str) -> bool {
            decision["decision_id"] == expected_decision_id
                && decision["capability"] == CAPABILITY
                && decision["obligation_id"] == self.obligation
                && decision["base_commit"] == self.base
                && decision["candidate_commit"] == self.head
                && decision["affected_commit"] == self.head
                && decision["tree_oid"] == self.tree
        }

        #[cfg(test)]
        fn decision_is_live(
            &self,
            response: &Value,
            project: &str,
            decision: &str,
            now: time::OffsetDateTime,
        ) -> bool {
            self.extract_live_decision(response, project, Some(decision), now)
                .is_some()
        }

        fn extract_live_decision(
            &self,
            response: &Value,
            project: &str,
            expected_decision: Option<&str>,
            now: time::OffsetDateTime,
        ) -> Option<ResolvedCloudDecision> {
            let decision_id = response["decision_id"].as_str()?;
            if let Some(expected) = expected_decision {
                if decision_id != expected {
                    return None;
                }
            } else if !uuid(decision_id) {
                return None;
            }
            if !self.matches_decision(response, project, decision_id) {
                return None;
            }
            if response["status"] != "valid_historical_exception"
                || response["current_generation_matches"] != true
            {
                return None;
            }
            let authority_basis = response["authority_basis"].as_str()?;
            if !matches!(
                authority_basis,
                "verified_repo_admin" | "delegated_repo_lead"
            ) {
                return None;
            }
            let mut min_expiry: Option<i64> = None;
            for field in ["expires_at", "authority_expires_at"] {
                let ts = parse_rfc3339_field(response, field)?;
                if ts <= now {
                    return None;
                }
                let epoch = ts.unix_timestamp();
                min_expiry = Some(min_expiry.map_or(epoch, |prev| prev.min(epoch)));
            }
            let expires_at_epoch = min_expiry?;
            let approver_label = extract_approver_label(response, authority_basis);
            Some(ResolvedCloudDecision {
                decision_id: decision_id.to_string(),
                authority_basis: authority_basis.to_string(),
                human_decision_maker: format!("cloud:{approver_label}({authority_basis})"),
                expires_at_epoch,
            })
        }
    }

    fn parse_rfc3339_field(value: &Value, field: &str) -> Option<time::OffsetDateTime> {
        use time::format_description::well_known::Rfc3339;
        value[field]
            .as_str()
            .and_then(|raw| time::OffsetDateTime::parse(raw, &Rfc3339).ok())
    }

    fn extract_approver_label<'a>(response: &'a Value, fallback: &'a str) -> &'a str {
        response["approved_by"]
            .as_str()
            .or_else(|| response["actor_account_id"].as_str())
            .or_else(|| response["actor_id"].as_str())
            .or_else(|| response["principal_id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
    }

    fn governance_rpc_for_session(bearer: &str) -> &'static str {
        if crate::core::cloud_dpop::is_dpop_access_token(bearer) {
            GOVERNANCE_AGENT_RPC
        } else {
            GOVERNANCE_RPC
        }
    }

    fn require_dpop_session(bearer: &str) -> Result<(), DecapodError> {
        if !crate::core::cloud_dpop::is_dpop_access_token(bearer) {
            return Err(error(
                "CLOUD_CONSENT_DPOP_REQUIRED: sender-bound Cloud consent requests and readback require an enrolled DPoP device session",
            ));
        }
        Ok(())
    }

    fn parse_consent_status(raw: &str) -> Option<CloudConsentStatus> {
        match raw {
            "pending" => Some(CloudConsentStatus::Pending),
            "authorized" => Some(CloudConsentStatus::Authorized),
            "denied" => Some(CloudConsentStatus::Denied),
            "expired" => Some(CloudConsentStatus::Expired),
            "superseded" => Some(CloudConsentStatus::Superseded),
            _ => None,
        }
    }

    fn validate_consent_url(raw: &str, request_id: &str) -> Result<String, DecapodError> {
        if raw.is_empty()
            || raw.len() > MAX_CONSENT_URL_BYTES
            || raw
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
            || raw.contains('#')
        {
            return Err(error(
                "CLOUD_CONSENT_LINK_INVALID: confirmation link must be a bounded HTTPS URL without fragments or whitespace",
            ));
        }
        let Some(rest) = raw.strip_prefix("https://") else {
            return Err(error(
                "CLOUD_CONSENT_LINK_INVALID: confirmation link must use the https:// scheme",
            ));
        };
        let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if authority.is_empty() || authority.contains('@') {
            return Err(error(
                "CLOUD_CONSENT_LINK_INVALID: confirmation link authority is invalid or contains embedded userinfo",
            ));
        }
        let Some((_, query)) = rest.split_once('?') else {
            return Err(error(
                "CLOUD_CONSENT_LINK_INVALID: confirmation link must bind governance_request query parameter",
            ));
        };
        let mut has_matching_request = false;
        for pair in query.split('&') {
            let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
            let key_lc = key.to_ascii_lowercase();
            if matches!(
                key_lc.as_str(),
                "token"
                    | "access_token"
                    | "refresh_token"
                    | "id_token"
                    | "code"
                    | "apikey"
                    | "api_key"
                    | "secret"
                    | "password"
                    | "grant"
                    | "authorization"
                    | "dpop"
                    | "session"
            ) {
                return Err(error(
                    "CLOUD_CONSENT_LINK_INVALID: confirmation link must not carry credential or grant parameters",
                ));
            }
            if key == "governance_request" && val == request_id {
                has_matching_request = true;
            }
        }
        if !has_matching_request {
            return Err(error(
                "CLOUD_CONSENT_LINK_INVALID: confirmation link does not match the exact request_id",
            ));
        }
        Ok(raw.to_string())
    }

    fn classify_dactyl_error(
        err: dactyl_db::DactylError,
        op_kind: OperationKind,
        metadata: &CloudResponseMetadata,
    ) -> ControlCallError {
        let disposition = err.operational_disposition_with_context(op_kind, None, Some(metadata));
        let code = disposition
            .code()
            .or_else(|| err.adapter_code())
            .unwrap_or("control_error");
        let detail = err.to_string();
        if code == "outcome_unknown"
            || disposition.outcome_class() == ServiceOutcomeClass::UncertainOutcome
            || err.adapter_code() == Some("outcome_unknown")
            || matches!(
                err.adapter_kind(),
                Some(
                    AdapterErrorKind::Timeout
                        | AdapterErrorKind::Transport
                        | AdapterErrorKind::Unavailable
                )
            )
        {
            return ControlCallError::Uncertain(detail);
        }
        if matches!(
            code,
            "request_not_found"
                | "decision_not_found"
                | "governance_decision_not_found"
                | "not_found"
        ) || matches!(err.adapter_kind(), Some(AdapterErrorKind::NotFound))
        {
            return ControlCallError::NotFound(detail);
        }
        if matches!(
            code,
            "request_conflict"
                | "decision_replay_conflict"
                | "repository_binding_mismatch"
                | "decision_binding_mismatch"
                | "request_authority_changed"
                | "request_expired"
        ) || matches!(
            err.adapter_kind(),
            Some(AdapterErrorKind::Conflict | AdapterErrorKind::VersionConflict)
        ) {
            return ControlCallError::Conflict(detail);
        }
        if matches!(
            err.adapter_kind(),
            Some(AdapterErrorKind::Authorization | AdapterErrorKind::Authentication)
        ) || matches!(
            code,
            "authorization_denied"
                | "governance_authority_denied"
                | "invalid_token"
                | "invalid_dpop_proof"
                | "entitlement_required"
        ) {
            return ControlCallError::Denied(detail);
        }
        ControlCallError::Invalid(detail)
    }

    fn generate_uuid_v4() -> Result<String, DecapodError> {
        use ring::rand::{SecureRandom, SystemRandom};
        let mut random = [0_u8; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_DECISION_ID_UNAVAILABLE"))?;
        random[6] = (random[6] & 0x0f) | 0x40;
        random[8] = (random[8] & 0x3f) | 0x80;
        let raw = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Ok(format!(
            "{}-{}-{}-{}-{}",
            &raw[..8],
            &raw[8..12],
            &raw[12..16],
            &raw[16..20],
            &raw[20..]
        ))
    }

    fn next_action_for_status(status: CloudConsentStatus, request_id: &str) -> String {
        match status {
            CloudConsentStatus::Pending => format!(
                "Share the bounded confirmation link with an authorized repository maintainer for out-of-band Cloud approval, then poll as the requesting agent with `decapod govern policy poll --request-id {request_id}` or consume via `decapod govern policy consume --cloud-request-id {request_id}` (or rerun `decapod validate`)."
            ),
            CloudConsentStatus::Authorized => format!(
                "Consume the verified decision as the requesting agent via `decapod govern policy consume --cloud-request-id {request_id}` or rerun `decapod validate`."
            ),
            CloudConsentStatus::Denied => {
                "Consent request was denied by repository authority; address the denial feedback before submitting a new candidate or consent request.".to_string()
            }
            CloudConsentStatus::Expired => {
                "Consent request or authorization expired; submit a new agent consent request via `decapod govern policy request` if the transition is still required.".to_string()
            }
            CloudConsentStatus::Superseded => {
                "Consent request or repository authority generation was superseded; refresh candidate state and submit a new agent consent request via `decapod govern policy request`.".to_string()
            }
            CloudConsentStatus::Uncertain => format!(
                "Service response was not confirmed; reconcile idempotently as the requesting agent with `decapod govern policy request --request-id {request_id}` or `decapod govern policy poll --request-id {request_id}`."
            ),
        }
    }

    fn error(message: &str) -> DecapodError {
        DecapodError::ValidationError(message.into())
    }

    fn git_text(root: &Path, args: &[&str]) -> Result<String, DecapodError> {
        let bytes = git_object(root, args)
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE"))?;
        String::from_utf8(bytes)
            .map(|text| text.trim().to_owned())
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_GIT_SUBJECT_INVALID"))
    }

    fn uuid(value: &str) -> bool {
        let sizes = [8, 4, 4, 4, 12];
        value.len() == 36
            && value.split('-').zip(sizes).all(|(part, size)| {
                part.len() == size && part.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }

    pub(super) fn verify_with_details(
        root: &Path,
        base: &str,
        head: &str,
        scope: &str,
        transition_id: &str,
        decision: &str,
    ) -> Result<Option<(String, ResolvedCloudDecision)>, DecapodError> {
        if !uuid(decision) {
            return Err(error("CLOUD_POLICY_APPROVAL_DECISION_ID_INVALID"));
        }
        let subject = Subject::for_scope(root, base, head, scope, transition_id)?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        let rpc = governance_rpc_for_session(&bearer);
        let request = subject.request("verify_decision", &routed.canonical_name, decision);
        let response = connector
            .control_request(
                rpc,
                &request,
                Some(&bearer),
                OperationKind::Read,
                ResourceBudget::default(),
            )
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_DECISION_UNAVAILABLE: verify the exact decision ID and authenticated repository access"))?;
        let live = subject.extract_live_decision(
            &response,
            &routed.canonical_name,
            Some(decision),
            time::OffsetDateTime::now_utc(),
        );
        Ok(live.map(|d| (routed.canonical_name, d)))
    }

    pub(super) fn verify(
        root: &Path,
        base: &str,
        head: &str,
        transition_id: &str,
        decision: &str,
    ) -> Result<bool, DecapodError> {
        Ok(verify_with_details(
            root,
            base,
            head,
            super::super::POLICY_TRANSITION_SCOPE,
            transition_id,
            decision,
        )?
        .is_some())
    }

    fn resolve_live_decision_with_connector(
        connector: &dactyl_db::CloudConnector,
        project_id: &str,
        bearer: &str,
        subject: &Subject<'_>,
    ) -> LiveDecisionLookup {
        let rpc = governance_rpc_for_session(bearer);
        let request = subject.resolve_live_request(project_id);
        let mut meta = CloudResponseMetadata::default();
        let response = match connector.control_request_with_metadata(
            rpc,
            &request,
            Some(bearer),
            None,
            OperationKind::Read,
            ResourceBudget::default(),
            &mut meta,
        ) {
            Ok(resp) => resp,
            Err(err) => match classify_dactyl_error(err, OperationKind::Read, &meta) {
                ControlCallError::Uncertain(detail) => {
                    return LiveDecisionLookup::Uncertain(detail);
                }
                _ => return LiveDecisionLookup::NotFound,
            },
        };
        match subject.extract_live_decision(
            &response,
            project_id,
            None,
            time::OffsetDateTime::now_utc(),
        ) {
            Some(live) => LiveDecisionLookup::Found(project_id.to_string(), live),
            None => LiveDecisionLookup::NotFound,
        }
    }

    /// Query `propodus_governance_agent_v1` (DPoP device sessions) or
    /// `propodus_governance_v1` (legacy bearer sessions) `action="resolve_live_decision"`
    /// for the exact `(project_id, base_commit, candidate_commit, tree_oid, obligation_id)`.
    pub(super) fn resolve_live_decision_outcome(
        root: &Path,
        base: &str,
        head: &str,
        scope: &str,
        transition_id: &str,
    ) -> Result<LiveDecisionLookup, DecapodError> {
        let subject = Subject::for_scope(root, base, head, scope, transition_id)?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        Ok(resolve_live_decision_with_connector(
            &connector,
            &routed.canonical_name,
            &bearer,
            &subject,
        ))
    }

    pub(super) fn resolve_live_decision(
        root: &Path,
        base: &str,
        head: &str,
        transition_id: &str,
    ) -> Result<Option<(String, ResolvedCloudDecision)>, DecapodError> {
        match resolve_live_decision_outcome(
            root,
            base,
            head,
            super::super::POLICY_TRANSITION_SCOPE,
            transition_id,
        )? {
            LiveDecisionLookup::Found(repo, decision) => Ok(Some((repo, decision))),
            LiveDecisionLookup::NotFound | LiveDecisionLookup::Uncertain(_) => Ok(None),
        }
    }

    pub(super) fn request_consent(
        root: &Path,
        subject_info: &ResolvedTransitionSubject,
        scope: &str,
        explicit_request_id: Option<&str>,
        rationale: &str,
        consequences: &str,
        expires_in_seconds: u64,
    ) -> Result<CloudConsentRequestResult, DecapodError> {
        if !(60..=MAX_APPROVAL_SECONDS as u64).contains(&expires_in_seconds) {
            return Err(error(
                "CLOUD_CONSENT_EXPIRY_INVALID: require 60 through 86400 seconds",
            ));
        }
        let rationale = rationale.trim();
        if rationale.is_empty() || rationale.len() > MAX_RATIONALE_BYTES {
            return Err(error(
                "CLOUD_CONSENT_RATIONALE_INVALID: rationale must be 1..=512 bytes",
            ));
        }
        let consequences = consequences.trim();
        if consequences.is_empty() || consequences.len() > MAX_CONSEQUENCES_BYTES {
            return Err(error(
                "CLOUD_CONSENT_CONSEQUENCES_INVALID: consequences must be 1..=1024 bytes",
            ));
        }
        let request_id = match explicit_request_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if !uuid(trimmed) {
                    return Err(error(
                        "CLOUD_CONSENT_REQUEST_ID_INVALID: expected canonical UUID",
                    ));
                }
                trimmed.to_ascii_lowercase()
            }
            None => generate_uuid_v4()?,
        };
        let subject = Subject::for_scope(
            root,
            &subject_info.base_sha,
            &subject_info.head_sha,
            scope,
            &subject_info.transition_id,
        )?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        require_dpop_session(&bearer)?;

        let payload = subject.consent_request_payload(
            &routed.canonical_name,
            &request_id,
            rationale,
            consequences,
            expires_in_seconds,
        );
        let mut meta = CloudResponseMetadata::default();
        let response = match connector.control_request_with_metadata(
            GOVERNANCE_AGENT_RPC,
            &payload,
            Some(&bearer),
            None,
            OperationKind::Write,
            ResourceBudget::default(),
            &mut meta,
        ) {
            Ok(resp) => resp,
            Err(err) => match classify_dactyl_error(err, OperationKind::Write, &meta) {
                ControlCallError::Uncertain(detail) => {
                    return Ok(CloudConsentRequestResult {
                        schema: CLOUD_CONSENT_REQUEST_SCHEMA.to_string(),
                        status: CloudConsentStatus::Uncertain,
                        operation_id: request_id.clone(),
                        next_action: next_action_for_status(
                            CloudConsentStatus::Uncertain,
                            &request_id,
                        ),
                        request_id,
                        project_id: routed.canonical_name,
                        organization_id: None,
                        capability: CAPABILITY.to_string(),
                        obligation_id: subject.obligation,
                        scope: subject.scope,
                        transition_id: subject.transition_id,
                        base_commit: subject.base.to_string(),
                        candidate_commit: subject.head.to_string(),
                        affected_commit: subject.head.to_string(),
                        tree_oid: subject.tree,
                        rationale: rationale.to_string(),
                        consequences: consequences.to_string(),
                        consent_url: None,
                        expires_at: None,
                        reused_existing: false,
                        grant_carried: false,
                        reconcilable: true,
                        detail: Some(detail),
                    });
                }
                ControlCallError::Conflict(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_CONFLICT: {detail}")));
                }
                ControlCallError::Denied(detail) => {
                    return Err(error(&format!(
                        "CLOUD_CONSENT_AUTHORIZATION_DENIED: {detail}"
                    )));
                }
                ControlCallError::NotFound(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_NOT_FOUND: {detail}")));
                }
                ControlCallError::Invalid(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_INVALID: {detail}")));
                }
            },
        };

        parse_request_consent_response(
            &subject,
            &routed.canonical_name,
            &request_id,
            rationale,
            consequences,
            &response,
            time::OffsetDateTime::now_utc(),
        )
    }

    fn parse_request_consent_response(
        subject: &Subject<'_>,
        project_id: &str,
        sent_request_id: &str,
        rationale: &str,
        consequences: &str,
        response: &Value,
        now: time::OffsetDateTime,
    ) -> Result<CloudConsentRequestResult, DecapodError> {
        if !subject.matches_subject(response, project_id) {
            return Err(error(
                "CLOUD_CONSENT_BINDING_MISMATCH: server response subject does not match exact repository, base, candidate, tree, and obligation",
            ));
        }
        let returned_request_id = response["request_id"]
            .as_str()
            .filter(|id| uuid(id))
            .ok_or_else(|| {
                error("CLOUD_CONSENT_RESPONSE_INVALID: missing or invalid request_id UUID")
            })?;
        let reused_existing = response["reused_existing"].as_bool().unwrap_or(false);
        if !reused_existing && !returned_request_id.eq_ignore_ascii_case(sent_request_id) {
            return Err(error(
                "CLOUD_CONSENT_BINDING_MISMATCH: response request_id does not match submitted operation_id",
            ));
        }
        let raw_status = response["status"].as_str().ok_or_else(|| {
            error("CLOUD_CONSENT_RESPONSE_INVALID: missing consent request status")
        })?;
        let mut status = parse_consent_status(raw_status).ok_or_else(|| {
            error(&format!(
                "CLOUD_CONSENT_RESPONSE_INVALID: unrecognized consent request status '{raw_status}'"
            ))
        })?;
        let expires_at = response["expires_at"].as_str().map(str::to_string);
        if status == CloudConsentStatus::Pending
            && parse_rfc3339_field(response, "expires_at").is_some_and(|ts| ts <= now)
        {
            status = CloudConsentStatus::Expired;
        }
        let raw_url = response["consent_url"].as_str().ok_or_else(|| {
            error("CLOUD_CONSENT_LINK_INVALID: missing confirmation link in consent response")
        })?;
        let consent_url = validate_consent_url(raw_url, returned_request_id)?;
        let organization_id = response["organization_id"].as_str().map(str::to_string);
        let returned_rationale = response["rationale"]
            .as_str()
            .unwrap_or(rationale)
            .to_string();
        let returned_consequences = response["consequences"]
            .as_str()
            .unwrap_or(consequences)
            .to_string();

        Ok(CloudConsentRequestResult {
            schema: CLOUD_CONSENT_REQUEST_SCHEMA.to_string(),
            status,
            operation_id: returned_request_id.to_string(),
            next_action: next_action_for_status(status, returned_request_id),
            request_id: returned_request_id.to_string(),
            project_id: project_id.to_string(),
            organization_id,
            capability: CAPABILITY.to_string(),
            obligation_id: subject.obligation.clone(),
            scope: subject.scope.clone(),
            transition_id: subject.transition_id.clone(),
            base_commit: subject.base.to_string(),
            candidate_commit: subject.head.to_string(),
            affected_commit: subject.head.to_string(),
            tree_oid: subject.tree.clone(),
            rationale: returned_rationale,
            consequences: returned_consequences,
            consent_url: Some(consent_url),
            expires_at,
            reused_existing,
            grant_carried: false,
            reconcilable: true,
            detail: None,
        })
    }

    pub(super) fn poll_consent_with_decision(
        root: &Path,
        subject_info: &ResolvedTransitionSubject,
        scope: &str,
        request_id: &str,
    ) -> Result<
        (
            CloudConsentPollResult,
            Option<(String, ResolvedCloudDecision)>,
        ),
        DecapodError,
    > {
        let request_id = request_id.trim();
        if !uuid(request_id) {
            return Err(error(
                "CLOUD_CONSENT_REQUEST_ID_INVALID: expected canonical UUID",
            ));
        }
        let subject = Subject::for_scope(
            root,
            &subject_info.base_sha,
            &subject_info.head_sha,
            scope,
            &subject_info.transition_id,
        )?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        require_dpop_session(&bearer)?;

        let payload = Subject::poll_request_payload(&routed.canonical_name, request_id);
        let mut meta = CloudResponseMetadata::default();
        let response = match connector.control_request_with_metadata(
            GOVERNANCE_AGENT_RPC,
            &payload,
            Some(&bearer),
            None,
            OperationKind::Read,
            ResourceBudget::default(),
            &mut meta,
        ) {
            Ok(resp) => resp,
            Err(err) => match classify_dactyl_error(err, OperationKind::Read, &meta) {
                ControlCallError::Uncertain(detail) => {
                    return Ok((
                        CloudConsentPollResult {
                            schema: CLOUD_CONSENT_POLL_SCHEMA.to_string(),
                            status: CloudConsentStatus::Uncertain,
                            request_id: request_id.to_string(),
                            operation_id: request_id.to_string(),
                            project_id: routed.canonical_name,
                            organization_id: None,
                            capability: CAPABILITY.to_string(),
                            obligation_id: subject.obligation,
                            scope: subject.scope,
                            transition_id: subject.transition_id,
                            base_commit: subject.base.to_string(),
                            candidate_commit: subject.head.to_string(),
                            affected_commit: subject.head.to_string(),
                            tree_oid: subject.tree,
                            consent_url: None,
                            expires_at: None,
                            decision_id: None,
                            authority_basis: None,
                            human_decision_maker: None,
                            live_valid: false,
                            denial_reason: None,
                            decided_at: None,
                            grant_carried: false,
                            detail: Some(detail),
                            next_action: next_action_for_status(
                                CloudConsentStatus::Uncertain,
                                request_id,
                            ),
                        },
                        None,
                    ));
                }
                ControlCallError::NotFound(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_NOT_FOUND: {detail}")));
                }
                ControlCallError::Denied(detail) => {
                    return Err(error(&format!(
                        "CLOUD_CONSENT_AUTHORIZATION_DENIED: {detail}"
                    )));
                }
                ControlCallError::Conflict(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_CONFLICT: {detail}")));
                }
                ControlCallError::Invalid(detail) => {
                    return Err(error(&format!("CLOUD_CONSENT_REQUEST_INVALID: {detail}")));
                }
            },
        };

        let now = time::OffsetDateTime::now_utc();
        evaluate_poll_response(
            &subject,
            &routed.canonical_name,
            request_id,
            &response,
            now,
            || {
                resolve_live_decision_with_connector(
                    &connector,
                    &routed.canonical_name,
                    &bearer,
                    &subject,
                )
            },
        )
    }

    fn evaluate_poll_response<F>(
        subject: &Subject<'_>,
        project_id: &str,
        expected_request_id: &str,
        response: &Value,
        now: time::OffsetDateTime,
        independent_live_resolve: F,
    ) -> Result<
        (
            CloudConsentPollResult,
            Option<(String, ResolvedCloudDecision)>,
        ),
        DecapodError,
    >
    where
        F: FnOnce() -> LiveDecisionLookup,
    {
        if !subject.matches_subject(response, project_id)
            || response["request_id"]
                .as_str()
                .is_none_or(|id| !id.eq_ignore_ascii_case(expected_request_id))
        {
            return Err(error(
                "CLOUD_CONSENT_BINDING_MISMATCH: polled request does not match exact repository, request_id, base, candidate, tree, and obligation",
            ));
        }
        let raw_status = response["status"]
            .as_str()
            .ok_or_else(|| error("CLOUD_CONSENT_RESPONSE_INVALID: missing consent poll status"))?;
        let raw_parsed = parse_consent_status(raw_status).ok_or_else(|| {
            error(&format!(
                "CLOUD_CONSENT_RESPONSE_INVALID: unrecognized consent poll status '{raw_status}'"
            ))
        })?;
        let consent_url = match response["consent_url"].as_str() {
            Some(url) => Some(validate_consent_url(url, expected_request_id)?),
            None => None,
        };
        let organization_id = response["organization_id"].as_str().map(str::to_string);
        let mut expires_at = response["expires_at"].as_str().map(str::to_string);
        let mut status = raw_parsed;
        let mut decision_id = response["decision_event_id"].as_str().map(str::to_string);
        let mut authority_basis: Option<String> = None;
        let mut human_decision_maker: Option<String> = None;
        let mut live_valid = false;
        let mut denial_reason: Option<String> = None;
        let mut decided_at: Option<String> = None;
        let mut detail: Option<String> = None;
        let mut resolved: Option<(String, ResolvedCloudDecision)> = None;

        match raw_parsed {
            CloudConsentStatus::Pending => {
                if parse_rfc3339_field(response, "expires_at").is_some_and(|ts| ts <= now) {
                    status = CloudConsentStatus::Expired;
                    detail = Some("consent request expiry timestamp has passed".to_string());
                }
            }
            CloudConsentStatus::Denied => {
                if let Some(denial) = response.get("denial").filter(|v| v.is_object()) {
                    if let Some(id) = denial["decision_id"].as_str() {
                        decision_id = Some(id.to_string());
                    }
                    authority_basis = denial["authority_basis"].as_str().map(str::to_string);
                    if let Some(basis) = authority_basis.as_deref() {
                        let label = extract_approver_label(denial, basis);
                        human_decision_maker = Some(format!("cloud:{label}({basis})"));
                    }
                    denial_reason = denial["reason"].as_str().map(str::to_string);
                    decided_at = denial["decided_at"].as_str().map(str::to_string);
                }
            }
            CloudConsentStatus::Expired => {
                detail = Some("consent request expired before authorization".to_string());
            }
            CloudConsentStatus::Superseded => {
                detail = Some("consent request was superseded".to_string());
            }
            CloudConsentStatus::Authorized => {
                let expected_dec_id = response["decision_event_id"]
                    .as_str()
                    .filter(|id| uuid(id))
                    .ok_or_else(|| {
                        error("CLOUD_CONSENT_BINDING_MISMATCH: authorized request missing valid decision_event_id")
                    })?;
                let dec = response
                    .get("decision")
                    .filter(|v| v.is_object())
                    .ok_or_else(|| {
                        error("CLOUD_CONSENT_BINDING_MISMATCH: authorized request missing embedded decision payload")
                    })?;
                if !subject.matches_embedded_decision(dec, expected_dec_id) {
                    return Err(error(
                        "CLOUD_CONSENT_BINDING_MISMATCH: embedded decision does not match exact candidate commit, tree, obligation, or decision_id",
                    ));
                }
                let basis = dec["authority_basis"].as_str().ok_or_else(|| {
                    error("CLOUD_CONSENT_AUTHORITY_INVALID: missing authority_basis")
                })?;
                if !matches!(basis, "verified_repo_admin" | "delegated_repo_lead") {
                    return Err(error(
                        "CLOUD_CONSENT_AUTHORITY_INVALID: unrecognized authority_basis",
                    ));
                }
                decision_id = Some(expected_dec_id.to_string());
                authority_basis = Some(basis.to_string());
                let label = extract_approver_label(dec, basis);
                human_decision_maker = Some(format!("cloud:{label}({basis})"));
                decided_at = dec["issued_at"].as_str().map(str::to_string);
                if let Some(dec_exp) = dec["expires_at"].as_str() {
                    expires_at = Some(dec_exp.to_string());
                }
                let dec_expired = dec["status"] == "expired_historical_exception"
                    || parse_rfc3339_field(dec, "expires_at").is_none_or(|ts| ts <= now);
                let gen_matches = dec["current_generation_matches"].as_bool().unwrap_or(false);
                let reported_live = dec["live_valid"].as_bool().unwrap_or(false);

                if dec_expired {
                    status = CloudConsentStatus::Expired;
                    detail = Some("authorized decision has expired".to_string());
                } else if !gen_matches {
                    status = CloudConsentStatus::Superseded;
                    detail = Some(
                        "repository authority generation changed since decision issuance"
                            .to_string(),
                    );
                } else if !reported_live {
                    live_valid = false;
                    detail = Some(
                        "provider authority is no longer live or was revoked since authorization"
                            .to_string(),
                    );
                } else {
                    // Independently validate live provider authority, authority_expires_at,
                    // expiry, and exact candidate binding before permitting consumption.
                    match independent_live_resolve() {
                        LiveDecisionLookup::Found(repo, live) => {
                            if live.decision_id.eq_ignore_ascii_case(expected_dec_id) {
                                live_valid = true;
                                human_decision_maker = Some(live.human_decision_maker.clone());
                                authority_basis = Some(live.authority_basis.clone());
                                resolved = Some((repo, live));
                            } else {
                                status = CloudConsentStatus::Superseded;
                                live_valid = false;
                                detail = Some(
                                    "live decision ID no longer matches this consent request"
                                        .to_string(),
                                );
                            }
                        }
                        LiveDecisionLookup::NotFound => {
                            live_valid = false;
                            detail = Some(
                                "independent live provider authority check rejected or could not find an active grant for this decision"
                                    .to_string(),
                            );
                        }
                        LiveDecisionLookup::Uncertain(err_detail) => {
                            status = CloudConsentStatus::Uncertain;
                            live_valid = false;
                            detail = Some(err_detail);
                        }
                    }
                }
            }
            CloudConsentStatus::Uncertain => unreachable!("not returned by parse_consent_status"),
        }

        let poll_result = CloudConsentPollResult {
            schema: CLOUD_CONSENT_POLL_SCHEMA.to_string(),
            status,
            request_id: expected_request_id.to_string(),
            operation_id: expected_request_id.to_string(),
            project_id: project_id.to_string(),
            organization_id,
            capability: CAPABILITY.to_string(),
            obligation_id: subject.obligation.clone(),
            scope: subject.scope.clone(),
            transition_id: subject.transition_id.clone(),
            base_commit: subject.base.to_string(),
            candidate_commit: subject.head.to_string(),
            affected_commit: subject.head.to_string(),
            tree_oid: subject.tree.clone(),
            consent_url,
            expires_at,
            decision_id,
            authority_basis,
            human_decision_maker,
            live_valid,
            denial_reason,
            decided_at,
            grant_carried: false,
            detail,
            next_action: next_action_for_status(status, expected_request_id),
        };
        Ok((poll_result, resolved))
    }

    pub(super) fn approve(
        root: &Path,
        transition_id: &str,
        lifetime: u64,
    ) -> Result<String, DecapodError> {
        if !(60..=MAX_APPROVAL_SECONDS as u64).contains(&lifetime) {
            return Err(error(
                "CLOUD_POLICY_APPROVAL_EXPIRY_INVALID: require 60 through 86400 seconds",
            ));
        }
        let branch = crate::core::workspace::resolve_base_branch(root, None);
        let base = git_text(
            root,
            &[
                "rev-parse",
                "--verify",
                &format!("refs/remotes/origin/{branch}^{{commit}}"),
            ],
        )?;
        let head = git_text(root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        let accepted = git_object(root, &["show", &format!("{base}:.decapod/config.toml")])
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE"))?;
        let candidate = git_object(root, &["show", &format!("{head}:.decapod/config.toml")])
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_GIT_SUBJECT_UNAVAILABLE"))?;
        let expected = super::super::transition_id_from_config(&base, &head, &accepted, &candidate)
            .map_err(|_| error("CLOUD_POLICY_APPROVAL_INVALID_SUBJECT: review the accepted target and candidate contracts"))?;
        if expected != transition_id {
            return Err(error(
                "CLOUD_POLICY_APPROVAL_TRANSITION_MISMATCH: rerun validation for the exact base and head",
            ));
        }
        let subject = Subject::new(root, &base, &head, transition_id)?;
        let decision = generate_uuid_v4()?;

        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        let mut request = subject.request("authorize_exception", &routed.canonical_name, &decision);
        request["expires_in_seconds"] = json!(lifetime);
        request["reason"] = json!(
            "Maintainer approval of the exact repository-readiness policy transition. Required proof still runs."
        );
        let response = connector
            .control_request(
                GOVERNANCE_RPC,
                &request,
                Some(&bearer),
                OperationKind::Write,
                ResourceBudget::default(),
            )
            .map_err(|_| DecapodError::ValidationError(format!(
                "CLOUD_POLICY_APPROVAL_UNCONFIRMED: the service did not confirm the request. Check repository governance authority and look up decision {decision} before retrying."
            )))?;
        if !subject.matches_decision(&response, &routed.canonical_name, &decision)
            || !matches!(
                response["status"].as_str(),
                Some("authorized" | "already_authorized")
            )
        {
            return Err(error("CLOUD_POLICY_APPROVAL_DECISION_MISMATCH"));
        }
        Ok(decision)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn sample_subject() -> Subject<'static> {
            let tid = "d".repeat(64);
            Subject {
                base: "a".repeat(40).leak(),
                head: "b".repeat(40).leak(),
                tree: "c".repeat(40),
                scope: "repo.pr-readiness.v1".into(),
                obligation: format!("repo.pr-readiness.v1:{tid}"),
                transition_id: tid,
            }
        }

        #[test]
        fn cloud_decision_requires_exact_live_repository_authority() {
            let subject = Subject {
                base: "base",
                head: "head",
                tree: "tree".into(),
                scope: "repo.pr-readiness.v1".into(),
                transition_id: "transition".into(),
                obligation: "repo.pr-readiness.v1:transition".into(),
            };
            let mut approved = subject.request("verify_decision", "owner/repo", "decision");
            approved["status"] = json!("valid_historical_exception");
            approved["current_generation_matches"] = json!(true);
            approved["authority_basis"] = json!("verified_repo_admin");
            approved["expires_at"] = json!("1970-01-01T00:00:10Z");
            approved["authority_expires_at"] = json!("1970-01-01T00:00:10Z");
            let now = time::OffsetDateTime::from_unix_timestamp(5).unwrap();
            assert!(subject.decision_is_live(&approved, "owner/repo", "decision", now));
            assert!(!subject.decision_is_live(&approved, "owner/other", "decision", now));
            assert!(!subject.decision_is_live(&approved, "owner/repo", "other", now));
            for field in [
                "base_commit",
                "candidate_commit",
                "tree_oid",
                "obligation_id",
                "authority_basis",
            ] {
                let mut mismatch = approved.clone();
                mismatch[field] = json!("wrong");
                assert!(!subject.decision_is_live(&mismatch, "owner/repo", "decision", now));
            }
            approved["current_generation_matches"] = json!(false);
            assert!(!subject.decision_is_live(&approved, "owner/repo", "decision", now));
            approved["current_generation_matches"] = json!(true);
            approved["authority_expires_at"] = json!("1970-01-01T00:00:05Z");
            assert!(!subject.decision_is_live(&approved, "owner/repo", "decision", now));
        }

        #[test]
        fn cloud_resolve_live_decision_auto_resolves_valid_and_rejects_invalid_or_unsupported() {
            let subject = sample_subject();
            let req = subject.resolve_live_request("owner/repo");
            assert_eq!(req["action"], "resolve_live_decision");
            assert!(req.get("decision_id").is_none());

            let decision_uuid = "12345678-1234-4234-8234-1234567890ab";
            let mut valid = subject.request("resolve_live_decision", "owner/repo", decision_uuid);
            valid["status"] = json!("valid_historical_exception");
            valid["current_generation_matches"] = json!(true);
            valid["authority_basis"] = json!("verified_repo_admin");
            valid["approved_by"] = json!("alice");
            valid["expires_at"] = json!("1970-01-01T00:05:00Z");
            valid["authority_expires_at"] = json!("1970-01-01T00:10:00Z");

            let now = time::OffsetDateTime::from_unix_timestamp(60).unwrap();
            let resolved = subject
                .extract_live_decision(&valid, "owner/repo", None, now)
                .expect("valid live cloud decision must resolve without env var");
            assert_eq!(resolved.decision_id, decision_uuid);
            assert_eq!(resolved.authority_basis, "verified_repo_admin");
            assert_eq!(
                resolved.human_decision_maker,
                "cloud:alice(verified_repo_admin)"
            );
            assert_eq!(resolved.expires_at_epoch, 300);

            // Propodus actor_account_id attribution works when approved_by is omitted.
            let mut actor_based = valid.clone();
            actor_based.as_object_mut().unwrap().remove("approved_by");
            actor_based["actor_account_id"] = json!("22222222-2222-4222-8222-222222222222");
            let resolved_actor = subject
                .extract_live_decision(&actor_based, "owner/repo", None, now)
                .expect("actor_account_id decision must resolve");
            assert_eq!(
                resolved_actor.human_decision_maker,
                "cloud:22222222-2222-4222-8222-222222222222(verified_repo_admin)"
            );

            // Wrong candidate commit fails closed.
            let mut wrong_head = valid.clone();
            wrong_head["candidate_commit"] = json!("e".repeat(40));
            assert!(
                subject
                    .extract_live_decision(&wrong_head, "owner/repo", None, now)
                    .is_none()
            );

            // Revoked / generation mismatch fails closed.
            let mut revoked = valid.clone();
            revoked["current_generation_matches"] = json!(false);
            assert!(
                subject
                    .extract_live_decision(&revoked, "owner/repo", None, now)
                    .is_none()
            );

            // Expired fails closed.
            let mut expired = valid.clone();
            expired["expires_at"] = json!("1970-01-01T00:01:00Z");
            assert!(
                subject
                    .extract_live_decision(&expired, "owner/repo", None, now)
                    .is_none()
            );

            // Non-UUID decision_id fails closed.
            let mut bad_uuid = valid.clone();
            bad_uuid["decision_id"] = json!("not-a-uuid");
            assert!(
                subject
                    .extract_live_decision(&bad_uuid, "owner/repo", None, now)
                    .is_none()
            );

            // Server returning unsupported / not_found payload fails closed gracefully (None).
            let unsupported = json!({"status": "unsupported", "error": "unknown action"});
            assert!(
                subject
                    .extract_live_decision(&unsupported, "owner/repo", None, now)
                    .is_none()
            );
        }

        #[test]
        fn consent_url_validation_rejects_unbounded_insecure_or_credential_bearing_links() {
            let req_id = "11111111-1111-4111-8111-111111111111";
            let valid = format!(
                "https://decapodlabs.ai/darkmatter/?governance_request={req_id}&project_id=owner%2Frepo"
            );
            assert_eq!(validate_consent_url(&valid, req_id).unwrap(), valid);
            for bad in [
                format!("http://decapodlabs.ai/darkmatter/?governance_request={req_id}"),
                format!("https://user@decapodlabs.ai/darkmatter/?governance_request={req_id}"),
                format!("https://decapodlabs.ai/darkmatter/?governance_request={req_id}#frag"),
                format!("https://decapodlabs.ai/darkmatter/?governance_request={req_id}&token=abc"),
                format!("https://decapodlabs.ai/darkmatter/?governance_request={req_id}&grant=1"),
                "https://decapodlabs.ai/darkmatter/?governance_request=22222222-2222-4222-8222-222222222222"
                    .to_string(),
                format!(
                    "https://decapodlabs.ai/darkmatter/?governance_request={req_id}&pad={}",
                    "x".repeat(MAX_CONSENT_URL_BYTES)
                ),
            ] {
                assert!(validate_consent_url(&bad, req_id).is_err(), "should reject {bad}");
            }
        }

        #[test]
        fn poll_evaluation_classifies_all_dispositions_and_verifies_live_authority() {
            let subject = sample_subject();
            let req_id = "11111111-1111-4111-8111-111111111111";
            let dec_id = "22222222-2222-4222-8222-222222222222";
            let url = format!(
                "https://decapodlabs.ai/darkmatter/?governance_request={req_id}&project_id=owner%2Frepo"
            );
            let now = time::OffsetDateTime::from_unix_timestamp(60).unwrap();

            let base_resp = |status: &str| {
                json!({
                    "version": 1,
                    "status": status,
                    "request_id": req_id,
                    "organization_id": "org-1",
                    "project_id": "owner/repo",
                    "capability": CAPABILITY,
                    "obligation_id": subject.obligation,
                    "base_commit": subject.base,
                    "candidate_commit": subject.head,
                    "affected_commit": subject.head,
                    "tree_oid": subject.tree,
                    "expires_at": "1970-01-01T00:05:00Z",
                    "consent_url": url,
                })
            };

            // Pending stays pending when non-expired, and flips to Expired when timestamp passed.
            let (pending, res) = evaluate_poll_response(
                &subject,
                "owner/repo",
                req_id,
                &base_resp("pending"),
                now,
                || unreachable!("pending must not resolve live decision"),
            )
            .unwrap();
            assert_eq!(pending.status, CloudConsentStatus::Pending);
            assert!(!pending.live_valid);
            assert!(!pending.grant_carried);
            assert!(res.is_none());

            let mut stale_pending = base_resp("pending");
            stale_pending["expires_at"] = json!("1970-01-01T00:01:00Z");
            let (exp_pending, _) = evaluate_poll_response(
                &subject,
                "owner/repo",
                req_id,
                &stale_pending,
                now,
                || unreachable!(),
            )
            .unwrap();
            assert_eq!(exp_pending.status, CloudConsentStatus::Expired);

            // Denied preserves denial metadata and carries no grant.
            let mut denied_resp = base_resp("denied");
            denied_resp["decision_event_id"] = json!(dec_id);
            denied_resp["denial"] = json!({
                "decision_id": dec_id,
                "actor_account_id": "33333333-3333-4333-8333-333333333333",
                "authority_basis": "verified_repo_admin",
                "reason": "missing security sign-off",
                "decided_at": "1970-01-01T00:00:50Z",
            });
            let (denied, _) = evaluate_poll_response(
                &subject,
                "owner/repo",
                req_id,
                &denied_resp,
                now,
                || unreachable!(),
            )
            .unwrap();
            assert_eq!(denied.status, CloudConsentStatus::Denied);
            assert_eq!(
                denied.denial_reason.as_deref(),
                Some("missing security sign-off")
            );
            assert!(!denied.live_valid);

            // Superseded is preserved.
            let (superseded, _) = evaluate_poll_response(
                &subject,
                "owner/repo",
                req_id,
                &base_resp("superseded"),
                now,
                || unreachable!(),
            )
            .unwrap();
            assert_eq!(superseded.status, CloudConsentStatus::Superseded);

            // Authorized requires BOTH embedded decision binding AND independent live resolution.
            let mut auth_resp = base_resp("authorized");
            auth_resp["decision_event_id"] = json!(dec_id);
            auth_resp["decision"] = json!({
                "status": "valid_historical_exception",
                "decision_id": dec_id,
                "capability": CAPABILITY,
                "current_generation_matches": true,
                "live_valid": true,
                "actor_account_id": "33333333-3333-4333-8333-333333333333",
                "authority_basis": "verified_repo_admin",
                "obligation_id": subject.obligation,
                "base_commit": subject.base,
                "candidate_commit": subject.head,
                "affected_commit": subject.head,
                "tree_oid": subject.tree,
                "issued_at": "1970-01-01T00:00:45Z",
                "expires_at": "1970-01-01T00:05:00Z",
            });

            let (auth_live, resolved) =
                evaluate_poll_response(&subject, "owner/repo", req_id, &auth_resp, now, || {
                    LiveDecisionLookup::Found(
                        "owner/repo".into(),
                        ResolvedCloudDecision {
                            decision_id: dec_id.into(),
                            authority_basis: "verified_repo_admin".into(),
                            human_decision_maker:
                                "cloud:33333333-3333-4333-8333-333333333333(verified_repo_admin)"
                                    .into(),
                            expires_at_epoch: 300,
                        },
                    )
                })
                .unwrap();
            assert_eq!(auth_live.status, CloudConsentStatus::Authorized);
            assert!(auth_live.live_valid);
            assert!(resolved.is_some());

            // Independent live resolve returning NotFound marks live_valid=false.
            let (revoked_live, resolved_none) =
                evaluate_poll_response(&subject, "owner/repo", req_id, &auth_resp, now, || {
                    LiveDecisionLookup::NotFound
                })
                .unwrap();
            assert_eq!(revoked_live.status, CloudConsentStatus::Authorized);
            assert!(!revoked_live.live_valid);
            assert!(resolved_none.is_none());

            // Independent live resolve returning Uncertain produces Uncertain.
            let (uncertain_live, _) =
                evaluate_poll_response(&subject, "owner/repo", req_id, &auth_resp, now, || {
                    LiveDecisionLookup::Uncertain("502 gateway".into())
                })
                .unwrap();
            assert_eq!(uncertain_live.status, CloudConsentStatus::Uncertain);
            assert!(!uncertain_live.live_valid);
        }
    }
}

#[cfg(feature = "supabase-cloud")]
fn build_cloud_verified_receipt(
    repo: String,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    decision: cloud::ResolvedCloudDecision,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let canonical = serde_json::to_vec(&(
        "decapod.cloud-transition-approval.v1",
        &repo,
        &decision.decision_id,
        &decision.authority_basis,
        &subject.base_sha,
        &subject.head_sha,
        &subject.tree_oid,
        &subject.transition_id,
    ))
    .map_err(|e| DecapodError::ValidationError(format!("serialization error: {e}")))?;
    let receipt_digest = format!("sha256:{:x}", Sha256::digest(&canonical));
    Ok(VerifiedReceiptDetails {
        human_decision_maker: decision.human_decision_maker,
        authority_basis: "cloud_governance_decision".to_string(),
        repo,
        base_sha: subject.base_sha.clone(),
        head_sha: subject.head_sha.clone(),
        tree_oid: subject.tree_oid.clone(),
        transition_id: subject.transition_id.clone(),
        scope: scope.to_string(),
        issued_at_epoch: now,
        expires_at_epoch: decision.expires_at_epoch,
        receipt_digest,
        signed_envelope_json: None,
        cloud_decision_id: Some(decision.decision_id),
        github_pr_number: None,
        github_review_id: None,
    })
}

#[cfg(feature = "supabase-cloud")]
pub(super) fn verify_cloud(
    root: &Path,
    base: &str,
    head: &str,
    transition_id: &str,
    decision: &str,
) -> Result<bool, PlanningFailure> {
    cloud::verify(root, base, head, transition_id, decision).map_err(|_| {
        invalid("CLOUD_POLICY_APPROVAL_DECISION_UNAVAILABLE: verify the exact decision ID and authenticated repository access")
    })
}

#[cfg(not(feature = "supabase-cloud"))]
pub(super) fn verify_cloud(
    _root: &Path,
    _base: &str,
    _head: &str,
    _transition_id: &str,
    _decision: &str,
) -> Result<bool, PlanningFailure> {
    Err(invalid(
        "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability",
    ))
}

/// Automatically query Decapod Cloud `resolve_live_decision` during validation.
/// Gracefully returns `Ok(false)` when unavailable or unsupported by the server.
pub(super) fn resolve_live_cloud_for_validation(
    root: &Path,
    base: &str,
    head: &str,
    transition_id: &str,
) -> Result<bool, PlanningFailure> {
    #[cfg(feature = "supabase-cloud")]
    {
        Ok(
            cloud::resolve_live_decision(root, base, head, transition_id)
                .ok()
                .flatten()
                .is_some(),
        )
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, base, head, transition_id);
        Ok(false)
    }
}

/// Agent-initiated Cloud consent request over signed DPoP Cloud transport
/// (`propodus_governance_agent_v1` `action="request_exception"`). Carries no grant
/// and returns a bounded confirmation link plus a stable operation ID (#2322).
pub(crate) fn request_cloud_consent(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    request_id: Option<&str>,
    rationale: &str,
    consequences: &str,
    expires_in_seconds: u64,
) -> Result<CloudConsentRequestResult, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    {
        cloud::request_consent(
            root,
            subject,
            scope,
            request_id,
            rationale,
            consequences,
            expires_in_seconds,
        )
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (
            root,
            subject,
            scope,
            request_id,
            rationale,
            consequences,
            expires_in_seconds,
        );
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

/// Sender-bound Cloud consent readback (`propodus_governance_agent_v1`
/// `action="poll_request"` plus independent `resolve_live_decision` check when authorized).
pub(crate) fn poll_cloud_consent(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    request_id: &str,
) -> Result<CloudConsentPollResult, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    {
        let (poll, _) = cloud::poll_consent_with_decision(root, subject, scope, request_id)?;
        Ok(poll)
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, subject, scope, request_id);
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

/// Sender-bound Cloud consent consumption for an exact `request_id`: polls the request
/// through the authenticated requesting scope, rejects `pending`/`denied`/`expired`/
/// `superseded`/`uncertain`/revoked outcomes fail-closed, and independently verifies
/// live provider authority, expiry, and candidate binding before returning a receipt (#2322).
pub(crate) fn verify_cloud_consent_request_receipt(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    request_id: &str,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    {
        let (poll, resolved) = cloud::poll_consent_with_decision(root, subject, scope, request_id)?;
        match (poll.status, poll.live_valid, resolved) {
            (CloudConsentStatus::Authorized, true, Some((repo, decision))) => {
                build_cloud_verified_receipt(repo, subject, scope, decision)
            }
            (CloudConsentStatus::Pending, _, _) => Err(DecapodError::ValidationError(format!(
                "CLOUD_CONSENT_PENDING: consent request '{}' is still pending human authorization. {}",
                poll.request_id, poll.next_action
            ))),
            (CloudConsentStatus::Denied, _, _) => Err(DecapodError::ValidationError(format!(
                "CLOUD_CONSENT_DENIED: consent request '{}' was denied by repository authority ({})",
                poll.request_id,
                poll.denial_reason
                    .as_deref()
                    .unwrap_or("no denial reason supplied")
            ))),
            (CloudConsentStatus::Expired, _, _) => Err(DecapodError::ValidationError(format!(
                "CLOUD_CONSENT_EXPIRED: consent request '{}' or its authorization has expired. {}",
                poll.request_id, poll.next_action
            ))),
            (CloudConsentStatus::Superseded, _, _) => Err(DecapodError::ValidationError(format!(
                "CLOUD_CONSENT_SUPERSEDED: consent request '{}' or repository authority generation was superseded. {}",
                poll.request_id, poll.next_action
            ))),
            (CloudConsentStatus::Uncertain, _, _) => Err(DecapodError::ValidationError(format!(
                "CLOUD_CONSENT_UNCERTAIN: consent request '{}' could not be confirmed due to transport uncertainty ({}). {}",
                poll.request_id,
                poll.detail.as_deref().unwrap_or("outcome_unknown"),
                poll.next_action
            ))),
            (CloudConsentStatus::Authorized, false, _)
            | (CloudConsentStatus::Authorized, true, None) => {
                Err(DecapodError::ValidationError(format!(
                    "CLOUD_CONSENT_AUTHORITY_INVALID: consent request '{}' is no longer backed by live provider authority ({})",
                    poll.request_id,
                    poll.detail
                        .as_deref()
                        .unwrap_or("provider authority unavailable or revoked")
                )))
            }
        }
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, subject, scope, request_id);
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

/// Verify and construct `VerifiedReceiptDetails` from a Decapod Cloud decision
/// (`cloud_decision_id = Some(uuid)` verifies that exact UUID; `None` queries
/// `resolve_live_decision` automatically).
pub(crate) fn verify_cloud_receipt(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    cloud_decision_id: Option<&str>,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    {
        let resolved = match cloud_decision_id {
            Some(decision) => cloud::verify_with_details(
                root,
                &subject.base_sha,
                &subject.head_sha,
                scope,
                &subject.transition_id,
                decision,
            )?,
            None => match cloud::resolve_live_decision_outcome(
                root,
                &subject.base_sha,
                &subject.head_sha,
                scope,
                &subject.transition_id,
            )? {
                cloud::LiveDecisionLookup::Found(repo, decision) => Some((repo, decision)),
                cloud::LiveDecisionLookup::NotFound => None,
                cloud::LiveDecisionLookup::Uncertain(detail) => {
                    return Err(DecapodError::ValidationError(format!(
                        "CLOUD_CONSENT_UNCERTAIN: live Cloud decision lookup could not be confirmed ({detail})"
                    )));
                }
            },
        };
        let Some((repo, decision)) = resolved else {
            return Err(DecapodError::ValidationError(
                "CLOUD_POLICY_APPROVAL_NOT_FOUND: no live Decapod Cloud governance decision matched this exact candidate base, head, tree, and transition_id".into(),
            ));
        };
        build_cloud_verified_receipt(repo, subject, scope, decision)
    }
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, subject, scope, cloud_decision_id);
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

pub(crate) fn approve_cloud(
    root: &Path,
    transition_id: &str,
    expires_in_seconds: u64,
) -> Result<String, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    return cloud::approve(root, transition_id, expires_in_seconds);
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, transition_id, expires_in_seconds);
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    fn hex(value: &[u8]) -> String {
        value.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn signature_requires_accepted_key_exact_transition_and_live_expiry() {
        let issuer = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let stranger = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
        let keys = serde_json::to_vec(&json!({
            "schema": SIGNERS_SCHEMA,
            "keys": {"maintainer": hex(issuer.public_key().as_ref())}
        }))
        .unwrap();
        let id = "f".repeat(64);
        let receipt = |signer: &Ed25519KeyPair, expires| {
            let message =
                serde_json::to_vec(&(APPROVAL_SCHEMA, "maintainer", &id, 10, expires)).unwrap();
            serde_json::to_vec(&json!({
                "schema": APPROVAL_SCHEMA, "key_id": "maintainer", "transition_id": id,
                "issued_at": 10, "expires_at": expires,
                "signature": hex(signer.sign(&message).as_ref())
            }))
            .unwrap()
        };
        let valid = receipt(&issuer, 20);
        assert!(signed_approval_is_live(&keys, &valid, &id, 11));
        assert!(!signed_approval_is_live(&keys, &valid, &id, 9));
        assert!(!signed_approval_is_live(&keys, &valid, &id, 20));
        assert!(!signed_approval_is_live(&keys, &valid, &"e".repeat(64), 11));
        assert!(!signed_approval_is_live(
            &keys,
            &receipt(&stranger, 20),
            &id,
            11
        ));
        assert!(!signed_approval_is_live(
            &keys,
            &receipt(&issuer, 86_411),
            &id,
            11
        ));
        assert!(!signed_approval_is_live(&keys, b"", &id, 11));
    }

    #[test]
    fn github_pr_review_requires_live_independent_exact_decision() {
        let subject = ResolvedTransitionSubject {
            repo: "DecapodLabs/decapod".into(),
            base_sha: "a".repeat(40),
            head_sha: "b".repeat(40),
            tree_oid: "c".repeat(40),
            transition_id: "d".repeat(64),
        };
        let account = |id, login: &str| GitHubReviewUser {
            id,
            login: login.into(),
            user_type: Some("User".into()),
        };
        let mut pr = GitHubPullRequestPayload {
            number: 42,
            state: "open".into(),
            head: GitHubPrRef {
                sha: subject.head_sha.clone(),
                repo: None,
            },
            base: GitHubPrRef {
                sha: subject.base_sha.clone(),
                repo: Some(GitHubPrRepo {
                    full_name: subject.repo.clone(),
                }),
            },
            user: Some(account(17, "contributor")),
        };
        let now = crate::core::time::parse_rfc3339("2026-12-08T17:10:00Z")
            .unwrap()
            .unix_timestamp();
        let review = GitHubPullReviewPayload {
            id: 1001,
            state: "APPROVED".into(),
            commit_id: Some(subject.head_sha.clone()),
            body: Some(format!(
                "Approved policy transition {}",
                subject.transition_id
            )),
            user: Some(account(18, "maintainer")),
            submitted_at: Some("2026-12-08T17:00:00Z".into()),
        };
        let verify = |pr: &GitHubPullRequestPayload,
                      reviews: &[GitHubPullReviewPayload],
                      reader_id,
                      expected_id,
                      permission: &str,
                      now| {
            verify_github_pr_review_payload(
                &subject.repo,
                &subject,
                "repo.pr-readiness.v1",
                42,
                pr,
                reviews,
                reader_id,
                expected_id,
                |_, _| Ok(permission.into()),
                now,
            )
        };
        let original_review = std::slice::from_ref(&review);
        let receipt = verify(&pr, original_review, 19, None, "maintain", now).unwrap();
        assert_eq!(receipt.human_decision_maker, "github:maintainer(MAINTAIN)");
        assert_eq!(receipt.authority_basis, "github_pr_review");
        assert_eq!(receipt.github_pr_number, Some(42));
        assert_eq!(receipt.github_review_id, Some(1001));
        assert_eq!(receipt.issued_at_epoch, now - 600);
        assert_eq!(receipt.expires_at_epoch, now + 3_000);
        assert_eq!(
            verify(&pr, original_review, 19, Some(1001), "maintain", now + 30).unwrap(),
            receipt,
        );
        assert!(verify(&pr, original_review, 18, None, "maintain", now).is_err());
        assert!(verify(&pr, original_review, 0, None, "maintain", now).is_err());
        assert!(verify(&pr, original_review, 19, Some(1002), "maintain", now).is_err());
        assert!(verify(&pr, original_review, 19, None, "read", now).is_err());
        assert!(verify(&pr, original_review, 19, None, "admin", now - 601).is_err());
        assert!(verify(&pr, original_review, 19, None, "admin", now + 3_000).is_err());

        for invalid in [
            GitHubPullReviewPayload {
                user: Some(account(17, "contributor")),
                ..review.clone()
            },
            GitHubPullReviewPayload {
                state: "COMMENTED".into(),
                ..review.clone()
            },
            GitHubPullReviewPayload {
                commit_id: Some("e".repeat(40)),
                ..review.clone()
            },
            GitHubPullReviewPayload {
                body: Some("LGTM".into()),
                ..review.clone()
            },
            GitHubPullReviewPayload {
                submitted_at: None,
                ..review.clone()
            },
        ] {
            assert!(verify(&pr, &[invalid], 19, None, "admin", now).is_err());
        }

        for state in ["DISMISSED", "CHANGES_REQUESTED"] {
            let superseding_review = GitHubPullReviewPayload {
                id: 1002,
                state: state.into(),
                user: Some(account(18, "renamed-maintainer")),
                ..review.clone()
            };
            let reviews = [review.clone(), superseding_review];
            assert!(verify(&pr, &reviews, 19, Some(1001), "admin", now).is_err());
        }
        let mut paginated_reviews = vec![review.clone(); 100];
        paginated_reviews.push(GitHubPullReviewPayload {
            id: 1101,
            state: "DISMISSED".into(),
            ..review.clone()
        });
        assert!(verify(&pr, &paginated_reviews, 19, Some(1001), "admin", now).is_err());

        pr.base.sha = "f".repeat(40);
        assert!(verify(&pr, original_review, 19, None, "admin", now).is_err());
    }
}
