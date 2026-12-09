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
    keys: BTreeMap<String, String>,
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
fn local_maintainer_signers_path() -> Option<PathBuf> {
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

/// Load trusted Ed25519 signer keys.
///
/// 1. Always checks `{base}:.decapod/repository-policy-signers.json` on the protected
///    base commit first. When present, only those pinned repository signers are trusted.
/// 2. In non-`ci_local` mode only, if the repository does not pin signers on base,
///    falls back to the machine-local maintainer signer trust store
///    (`~/.config/decapod/maintainer-signers.json`), enabling local/solo repos to
///    use Ed25519 receipts without needing Cloud.
fn load_trusted_signers(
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
        return read_bounded_regular_file(&local_path, 16 * 1024).map_err(|e| {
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
    Ok(signed_approval_is_live(
        &keys,
        envelope,
        transition_id,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    ))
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
        if trimmed.len() > 4096 {
            return Err(DecapodError::ValidationError(
                "POLICY_APPROVAL_ENVELOPE_INVALID: signed receipt exceeds 4096 bytes".into(),
            ));
        }
        trimmed.as_bytes().to_vec()
    } else {
        read_bounded_regular_file(Path::new(trimmed), 4096)?
    };
    let envelope_str = String::from_utf8(envelope_bytes.clone()).map_err(|_| {
        DecapodError::ValidationError(
            "POLICY_APPROVAL_ENVELOPE_INVALID: signed receipt must be valid UTF-8 JSON".into(),
        )
    })?;
    let keys = load_trusted_signers(root, &subject.base_sha, ci_local)
        .map_err(|e| DecapodError::ValidationError(format!("{e}")))?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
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
    use dactyl_db::{OperationKind, ResourceBudget};
    use serde_json::{Value, json};

    const GOVERNANCE_RPC: &str = "propodus_governance_v1";
    const GOVERNANCE_AGENT_RPC: &str = "propodus_governance_agent_v1";
    const CONSENT_CONSEQUENCES: &str =
        "Permits this exact transition. Required proof, admission, and validation still apply.";

    fn governance_read_rpc(bearer: &str) -> &'static str {
        if crate::core::cloud_dpop::is_dpop_access_token(bearer) {
            GOVERNANCE_AGENT_RPC
        } else {
            GOVERNANCE_RPC
        }
    }
    const CAPABILITY: &str = "governance.exception.authorize";

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct ResolvedCloudDecision {
        pub(super) decision_id: String,
        pub(super) authority_basis: String,
        pub(super) human_decision_maker: String,
        pub(super) expires_at_epoch: i64,
    }

    struct Subject<'a> {
        base: &'a str,
        head: &'a str,
        tree: String,
        obligation: String,
    }

    impl<'a> Subject<'a> {
        fn new(
            root: &Path,
            base: &'a str,
            head: &'a str,
            transition_id: &str,
        ) -> Result<Self, DecapodError> {
            if decode_hex::<20>(base).is_none()
                || decode_hex::<20>(head).is_none()
                || decode_hex::<32>(transition_id).is_none()
            {
                return Err(error("CLOUD_POLICY_APPROVAL_INVALID_SUBJECT"));
            }
            let tree = git_text(
                root,
                &["rev-parse", "--verify", &format!("{head}^{{tree}}")],
            )?;
            Ok(Self {
                base,
                head,
                tree,
                obligation: format!("{}:{transition_id}", super::super::POLICY_TRANSITION_SCOPE),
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

        fn matches_decision(&self, response: &Value, project: &str, decision: &str) -> bool {
            response["version"] == 1
                && response["project_id"] == project
                && response["decision_id"] == decision
                && response["capability"] == CAPABILITY
                && response["obligation_id"] == self.obligation
                && response["base_commit"] == self.base
                && response["candidate_commit"] == self.head
                && response["affected_commit"] == self.head
                && response["tree_oid"] == self.tree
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
            use time::format_description::well_known::Rfc3339;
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
                let ts = response[field]
                    .as_str()
                    .and_then(|value| time::OffsetDateTime::parse(value, &Rfc3339).ok())?;
                if ts <= now {
                    return None;
                }
                let epoch = ts.unix_timestamp();
                min_expiry = Some(min_expiry.map_or(epoch, |prev| prev.min(epoch)));
            }
            let expires_at_epoch = min_expiry?;
            let approver_label = response["approved_by"]
                .as_str()
                .or_else(|| response["actor_id"].as_str())
                .or_else(|| response["principal_id"].as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(authority_basis);
            Some(ResolvedCloudDecision {
                decision_id: decision_id.to_string(),
                authority_basis: authority_basis.to_string(),
                human_decision_maker: format!("cloud:{approver_label}({authority_basis})"),
                expires_at_epoch,
            })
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
        transition_id: &str,
        decision: &str,
    ) -> Result<Option<(String, ResolvedCloudDecision)>, DecapodError> {
        if !uuid(decision) {
            return Err(error("CLOUD_POLICY_APPROVAL_DECISION_ID_INVALID"));
        }
        let subject = Subject::new(root, base, head, transition_id)?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        let rpc = governance_read_rpc(&bearer);
        let request = if rpc == GOVERNANCE_AGENT_RPC {
            subject.resolve_live_request(&routed.canonical_name)
        } else {
            subject.request("verify_decision", &routed.canonical_name, decision)
        };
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
        Ok(verify_with_details(root, base, head, transition_id, decision)?.is_some())
    }

    /// Query the governance surface for the authenticated transport `action="resolve_live_decision"` for the
    /// exact `(project_id, base_commit, candidate_commit, tree_oid, obligation_id)`.
    /// Returns `Ok(None)` when no live decision exists or when the server has not
    /// yet deployed `resolve_live_decision` (graceful fail-closed fallback).
    pub(super) fn resolve_live_decision(
        root: &Path,
        base: &str,
        head: &str,
        transition_id: &str,
    ) -> Result<Option<(String, ResolvedCloudDecision)>, DecapodError> {
        let subject = Subject::new(root, base, head, transition_id)?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        let request = subject.resolve_live_request(&routed.canonical_name);
        let response = match connector.control_request(
            governance_read_rpc(&bearer),
            &request,
            Some(&bearer),
            OperationKind::Read,
            ResourceBudget::default(),
        ) {
            Ok(resp) => resp,
            Err(_) => return Ok(None),
        };
        let live = subject.extract_live_decision(
            &response,
            &routed.canonical_name,
            None,
            time::OffsetDateTime::now_utc(),
        );
        Ok(live.map(|d| (routed.canonical_name, d)))
    }

    fn request_matches(subject: &Subject<'_>, response: &Value, project: &str) -> bool {
        response["version"] == 1
            && response["project_id"] == project
            && response["capability"] == CAPABILITY
            && response["obligation_id"] == subject.obligation
            && response["base_commit"] == subject.base
            && response["candidate_commit"] == subject.head
            && response["affected_commit"] == subject.head
            && response["tree_oid"] == subject.tree
    }

    fn consent_link(raw: &str, project: &str, request_id: &str) -> bool {
        if !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
        {
            return false;
        }
        let encoded_project = project.replace('/', "%2F");
        raw == format!(
            "https://decapodlabs.ai/darkmatter/?governance_request={request_id}&project_id={encoded_project}"
        )
    }

    fn extract_consent_state(
        subject: &Subject<'_>,
        response: &Value,
        project: &str,
        operation: &str,
        proposal: Option<&CloudConsentProposal<'_>>,
    ) -> Option<Value> {
        use time::format_description::well_known::Rfc3339;

        if !request_matches(subject, response, project) {
            return None;
        }
        let request_id = response["request_id"]
            .as_str()
            .filter(|value| uuid(value))?;
        let reused = response["reused_existing"] == true;
        if let Some(proposal) = proposal {
            if response["rationale"] != proposal.rationale.trim()
                || response["consequences"] != CONSENT_CONSEQUENCES
            {
                return None;
            }
        }
        if request_id != operation && (proposal.is_none() || !reused) {
            return None;
        }
        let status = response["status"].as_str()?;
        if !matches!(status, "pending" | "authorized" | "denied" | "expired") {
            return None;
        }
        let expires = response["expires_at"].as_str()?;
        let expires_at = time::OffsetDateTime::parse(expires, &Rfc3339).ok()?;
        let url = if status == "pending" {
            if expires_at <= time::OffsetDateTime::now_utc() {
                return None;
            }
            let raw = response["consent_url"].as_str()?;
            consent_link(raw, project, request_id).then_some(raw)?
        } else {
            ""
        };
        let decision = response["decision_event_id"]
            .as_str()
            .filter(|value| uuid(value));
        if proposal.is_none() && matches!(status, "authorized" | "denied") && decision.is_none() {
            return None;
        }
        Some(json!({
            "version": 1,
            "status": status,
            "operation_id": operation,
            "request_id": request_id,
            "project_id": project,
            "obligation_id": subject.obligation,
            "base_commit": subject.base,
            "candidate_commit": subject.head,
            "tree_oid": subject.tree,
            "expires_at": expires,
            "decision_id": decision,
            "consent_url": (status == "pending").then_some(url),
            "reused_existing": reused,
        }))
    }

    pub(super) fn consent(
        root: &Path,
        subject: &ResolvedTransitionSubject,
        operation: &str,
        proposal: Option<&CloudConsentProposal<'_>>,
    ) -> Result<Value, DecapodError> {
        if !uuid(operation) {
            return Err(error(
                "CLOUD_CONSENT_OPERATION_ID_INVALID: supply a UUID to identify retries",
            ));
        }
        if let Some(proposal) = proposal
            && (!(1..=512).contains(&proposal.rationale.trim().len())
                || !(60..=86400).contains(&proposal.expires_in_seconds))
        {
            return Err(error(
                "CLOUD_CONSENT_INPUT_INVALID: require a rationale and an expiry between 60 and 86400 seconds",
            ));
        }
        let operation = operation.to_ascii_lowercase();
        let accepted = git_object(
            root,
            &[
                "show",
                &format!("{}:.decapod/config.toml", subject.base_sha),
            ],
        )
        .map_err(|_| error("CLOUD_CONSENT_GIT_SUBJECT_UNAVAILABLE"))?;
        let candidate = git_object(
            root,
            &[
                "show",
                &format!("{}:.decapod/config.toml", subject.head_sha),
            ],
        )
        .map_err(|_| error("CLOUD_CONSENT_GIT_SUBJECT_UNAVAILABLE"))?;
        let transition = super::super::transition_id_from_config(
            &subject.base_sha,
            &subject.head_sha,
            &accepted,
            &candidate,
        )
        .map_err(|_| error("CLOUD_CONSENT_TRANSITION_MISMATCH"))?;
        if transition != subject.transition_id {
            return Err(error(
                "CLOUD_CONSENT_TRANSITION_MISMATCH: review the committed base and candidate",
            ));
        }
        let subject = Subject::new(
            root,
            &subject.base_sha,
            &subject.head_sha,
            &subject.transition_id,
        )?;
        let identity = crate::core::repo_identity::resolve_repository_identity(root)?;
        let (connector, routed, bearer) =
            crate::core::cloud_client::connect_control(root, &identity)?;
        if !crate::core::cloud_dpop::is_dpop_access_token(&bearer) {
            return Err(error("CLOUD_CONSENT_SIGNED_SESSION_REQUIRED"));
        }
        let project = &routed.canonical_name;
        use crate::core::cloud_proof::{
            CloudControlDenialKind, DactylProofControlTransport, ProofControlTransport,
        };
        let transport = DactylProofControlTransport::new(connector, bearer);
        let response = if let Some(proposal) = proposal {
            let request = json!({
                "version": 1,
                "action": "request_exception",
                "project_id": project,
                "request_id": operation,
                "capability": CAPABILITY,
                "obligation_id": subject.obligation,
                "base_commit": subject.base,
                "candidate_commit": subject.head,
                "affected_commit": subject.head,
                "tree_oid": subject.tree,
                "rationale": proposal.rationale.trim(),
                "consequences": CONSENT_CONSEQUENCES,
                "expires_in_seconds": proposal.expires_in_seconds,
            });
            transport.write_control(GOVERNANCE_AGENT_RPC, &request)
        } else {
            let request = json!({
                "version": 1,
                "action": "poll_request",
                "project_id": project,
                "request_id": operation,
            });
            transport.read_control(GOVERNANCE_AGENT_RPC, &request)
        };
        let response = response.map_err(|refusal| {
            let label = match refusal.kind {
                CloudControlDenialKind::EntitlementForbidden => "CLOUD_CONSENT_AUTHORITY_DENIED",
                CloudControlDenialKind::Conflict => "CLOUD_CONSENT_REQUEST_CONFLICT",
                CloudControlDenialKind::InvalidRequest
                | CloudControlDenialKind::PayloadTooLarge => "CLOUD_CONSENT_REQUEST_REFUSED",
                CloudControlDenialKind::QuotaRateLimited => "CLOUD_CONSENT_RATE_LIMITED",
                CloudControlDenialKind::OutcomeUnknown | CloudControlDenialKind::Unavailable => {
                    "CLOUD_CONSENT_UNCONFIRMED"
                }
            };
            error(&format!(
                "{label}: inspect consent status for operation {operation}"
            ))
        })?;
        extract_consent_state(&subject, &response, project, &operation, proposal).ok_or_else(|| {
            error("CLOUD_CONSENT_RESPONSE_MISMATCH: recheck the exact request and candidate")
        })
    }

    pub(super) fn approve(
        root: &Path,
        transition_id: &str,
        lifetime: u64,
    ) -> Result<String, DecapodError> {
        use ring::rand::{SecureRandom, SystemRandom};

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
        let decision = format!(
            "{}-{}-{}-{}-{}",
            &raw[..8],
            &raw[8..12],
            &raw[12..16],
            &raw[16..20],
            &raw[20..]
        );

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

        #[test]
        fn cloud_decision_requires_exact_live_repository_authority() {
            let subject = Subject {
                base: "base",
                head: "head",
                tree: "tree".into(),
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
        fn cloud_consent_requires_exact_subject_and_trusted_confirmation_link() {
            let subject = Subject {
                base: "1111111111111111111111111111111111111111",
                head: "2222222222222222222222222222222222222222",
                tree: "3333333333333333333333333333333333333333".into(),
                obligation: "repo.pr-readiness.v1:checked".into(),
            };
            let operation = "00000000-0000-4000-8000-000000000559";
            let canonical = "00000000-0000-4000-8000-000000000560";
            let proposal = CloudConsentProposal {
                rationale: "Human review of the exact transition",
                expires_in_seconds: 3600,
            };
            let receipt = json!({
                "version":1, "status":"pending", "request_id":operation, "project_id":"owner/repo",
                "capability":CAPABILITY, "obligation_id":subject.obligation, "base_commit":subject.base,
                "candidate_commit":subject.head, "affected_commit":subject.head, "tree_oid":subject.tree,
                "rationale":proposal.rationale, "consequences":CONSENT_CONSEQUENCES, "expires_at":"2099-01-01T00:00:00Z",
                "consent_url":format!("https://decapodlabs.ai/darkmatter/?governance_request={operation}&project_id=owner%2Frepo"),
            });
            let checked =
                extract_consent_state(&subject, &receipt, "owner/repo", operation, Some(&proposal))
                    .unwrap();
            assert_eq!(checked["request_id"], operation);
            assert!(checked["decision_id"].is_null());
            let mut wrong = receipt.clone();
            wrong["candidate_commit"] = json!("4444444444444444444444444444444444444444");
            assert!(
                extract_consent_state(&subject, &wrong, "owner/repo", operation, Some(&proposal))
                    .is_none()
            );
            let mut wrong = receipt.clone();
            wrong["consent_url"] = json!("https://decapodlabs.ai.invalid/darkmatter/");
            assert!(
                extract_consent_state(&subject, &wrong, "owner/repo", operation, Some(&proposal))
                    .is_none()
            );
            let mut reused = receipt;
            reused["request_id"] = json!(canonical);
            reused["consent_url"] = json!(format!(
                "https://decapodlabs.ai/darkmatter/?governance_request={canonical}&project_id=owner%2Frepo"
            ));
            assert!(
                extract_consent_state(&subject, &reused, "owner/repo", operation, Some(&proposal))
                    .is_none()
            );
            reused["reused_existing"] = json!(true);
            let checked =
                extract_consent_state(&subject, &reused, "owner/repo", operation, Some(&proposal))
                    .unwrap();
            assert_eq!(checked["request_id"], canonical);
            assert_eq!(checked["operation_id"], operation);
            assert!(
                extract_consent_state(&subject, &reused, "owner/repo", operation, None).is_none()
            );
            reused["status"] = json!("denied");
            assert!(
                extract_consent_state(&subject, &reused, "owner/repo", canonical, None).is_none()
            );
            reused["decision_event_id"] = json!(operation);
            let checked =
                extract_consent_state(&subject, &reused, "owner/repo", canonical, None).unwrap();
            assert_eq!(checked["status"], "denied");
            assert!(checked["consent_url"].is_null());
        }

        #[test]
        fn cloud_consent_uses_the_authorized_surface_for_each_transport() {
            assert_eq!(governance_read_rpc("dpc_at_fixture"), GOVERNANCE_AGENT_RPC);
            assert_eq!(governance_read_rpc("signed-human-fixture"), GOVERNANCE_RPC);
        }

        #[test]
        fn cloud_resolve_live_decision_auto_resolves_valid_and_rejects_invalid_or_unsupported() {
            let subject = Subject {
                base: "a".repeat(40).leak(),
                head: "b".repeat(40).leak(),
                tree: "c".repeat(40),
                obligation: format!("repo.pr-readiness.v1:{}", "d".repeat(64)),
            };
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
    }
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
                &subject.transition_id,
                decision,
            )?,
            None => cloud::resolve_live_decision(
                root,
                &subject.base_sha,
                &subject.head_sha,
                &subject.transition_id,
            )?,
        };
        let Some((repo, decision)) = resolved else {
            return Err(DecapodError::ValidationError(
                "CLOUD_POLICY_APPROVAL_NOT_FOUND: no live Decapod Cloud governance decision matched this exact candidate base, head, tree, and transition_id. Request independent human consent with `decapod govern policy request-consent` and inspect it with `decapod govern policy consent-status`.".into(),
            ));
        };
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
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (root, subject, scope, cloud_decision_id);
        Err(DecapodError::NotImplemented(
            "CLOUD_POLICY_APPROVAL_UNSUPPORTED: this build requires the supabase-cloud capability"
                .into(),
        ))
    }
}

pub(crate) struct CloudConsentProposal<'a> {
    pub rationale: &'a str,
    pub expires_in_seconds: u64,
}

pub(crate) fn cloud_consent(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    operation: &str,
    proposal: Option<&CloudConsentProposal<'_>>,
) -> Result<serde_json::Value, DecapodError> {
    #[cfg(feature = "supabase-cloud")]
    return cloud::consent(root, subject, operation, proposal);
    #[cfg(not(feature = "supabase-cloud"))]
    {
        let _ = (
            root,
            subject,
            operation,
            proposal.map(|p| (p.rationale, p.expires_in_seconds)),
        );
        Err(DecapodError::NotImplemented(
            "CLOUD_CONSENT_UNSUPPORTED: this build requires the supabase-cloud capability".into(),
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
