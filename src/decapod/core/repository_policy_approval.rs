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
pub const CONTRACT_TRANSITION_SCOPE: &str = "repo.pr-readiness.v1.contract-transition";
pub const CONTRACT_TRANSITION_SCHEMA: &str = "decapod.dual-root-contract-transition.v1";
pub const CONTRACT_TRANSITION_APPROVAL_SCHEMA: &str =
    "decapod.dual-root-contract-transition-approval.v1";
pub const CONTRACT_TRANSITION_APPROVAL_ENV: &str = "DECAPOD_CONTRACT_TRANSITION_APPROVAL";
const MAX_RETIRED_VERIFIERS: usize = 64;
const MAX_CONTRACT_TRANSITION_REASON_BYTES: usize = 512;
const MAX_APPROVAL_SECONDS: i64 = 86_400;
const DEFAULT_GITHUB_PR_APPROVAL_SECONDS: i64 = 3_600;
pub(super) const SIGNED_APPROVAL_ENV: &str = "DECAPOD_REPO_TRANSITION_APPROVAL";
pub(super) const CLOUD_DECISION_ENV: &str = "DECAPOD_REPO_TRANSITION_DECISION_ID";

/// Exact retired verifier path bound to its exact candidate replacement file
/// SHA-256 digest for an owner-authorized Layer B contract transition (#2818).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct RetiredVerifierEntry {
    pub path: String,
    pub candidate_sha256: String,
}

/// Exact-tuple payload describing an owner-authorized Layer B contract
/// transition / verifier retirement (#2818).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DualRootContractTransitionPayload {
    pub schema: String,
    pub accepted_base_sha: String,
    pub retired_verifiers: Vec<RetiredVerifierEntry>,
    pub reason: String,
}

/// Maintainer-signed Ed25519 approval envelope for an exact Layer B contract
/// transition / verifier retirement (#2818).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SignedContractTransitionApproval {
    pub schema: String,
    pub key_id: String,
    pub transition_id: String,
    pub accepted_base_sha: String,
    pub retired_verifiers: Vec<RetiredVerifierEntry>,
    pub reason: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub signature: String,
}

/// Read-only prepared subject emitted by `decapod govern policy contract-transition prepare`.
/// Carries no grant and cannot self-authorize.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PreparedContractTransitionSubject {
    pub schema: String,
    pub scope: String,
    pub repo: String,
    pub transition_id: String,
    pub accepted_base_sha: String,
    pub candidate_head_sha: String,
    pub tree_oid: String,
    pub retired_verifiers: Vec<RetiredVerifierEntry>,
    pub reason: String,
    pub approval_schema: String,
}

/// Fully verified, auditable owner-authorized Layer B contract transition
/// recorded in dual-root validation evidence and native readiness receipts (#2818).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerifiedContractTransition {
    pub schema: String,
    pub transition_id: String,
    pub accepted_base_sha: String,
    pub retired_verifiers: Vec<RetiredVerifierEntry>,
    pub authorizing_principal: String,
    pub authority_basis: String,
    pub requesting_agent: String,
    pub reason: String,
    pub issued_at: String,
    pub expires_at: String,
    pub receipt_digest: String,
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_issue_number: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_comment_id: Option<u64>,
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
    #[allow(dead_code)]
    pub(super) ci_local: bool,
    #[allow(dead_code)]
    pub(super) signed: Option<std::ffi::OsString>,
    #[allow(dead_code)]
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
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Signers {
    schema: String,
    #[serde(default)]
    keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    webauthn_keys: BTreeMap<String, serde_json::Value>,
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
    verify_signed_subject(keys, envelope, expected_id, now, APPROVAL_SCHEMA)
        .map(|(approval, _)| approval)
}

fn verify_signed_subject(
    keys: &[u8],
    envelope: &[u8],
    expected_id: &str,
    now: i64,
    domain: &str,
) -> Option<(SignedApproval, [u8; 32])> {
    use ring::signature::{ED25519, UnparsedPublicKey};

    if keys.len() > 32 * 1024 || envelope.len() > 4096 {
        return None;
    }
    let signers = serde_json::from_slice::<Signers>(keys).ok()?;
    let approval = serde_json::from_slice::<SignedApproval>(envelope).ok()?;
    if signers.schema != SIGNERS_SCHEMA
        || approval.schema != domain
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
        domain,
        &approval.key_id,
        &approval.transition_id,
        approval.issued_at,
        approval.expires_at,
    ))
    .ok()?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&message, &signature)
        .ok()?;
    Some((approval, key))
}

/// Signer identity is a pinned public key. It does not identify a person or role.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssignmentSignature {
    pub key_id: String,
    pub verification_key_digest: String,
    pub signature_digest: String,
    pub issued_at: i64,
    pub expires_at: i64,
}

pub(crate) fn verify_assignment_signature(
    root: &Path,
    base: &str,
    envelope: &[u8],
    subject: &str,
    now: i64,
) -> Option<AssignmentSignature> {
    let main = crate::core::workspace::get_main_repo_root(root).ok()?;
    let (_, _, revision, _) = crate::core::db_maintenance::resolve_repository_policy(&main).ok()?;
    let (accepted, kind) = revision.split_once(':')?;
    if !matches!(kind, "clean" | "accepted-ref") || accepted != base {
        return None;
    }
    // Never fall back to a key supplied by this checkout or the local operator.
    let keys = load_trusted_signers(root, accepted, true).ok()?;
    let (approval, key) = verify_signed_subject(
        &keys,
        envelope,
        subject,
        now,
        "decapod.action-assignment-approval.v1",
    )?;
    let signature = decode_hex::<64>(&approval.signature)?;
    Some(AssignmentSignature {
        key_id: approval.key_id,
        verification_key_digest: format!("sha256:{:x}", Sha256::digest(key)),
        signature_digest: format!("sha256:{:x}", Sha256::digest(signature)),
        issued_at: approval.issued_at,
        expires_at: approval.expires_at,
    })
}

#[cfg(test)]
fn signed_approval_is_live(keys: &[u8], envelope: &[u8], expected_id: &str, now: i64) -> bool {
    verify_signed_approval_record(keys, envelope, expected_id, now).is_some()
}

/// Fail-closed re-verification of an Ed25519 transition receipt against signers
/// trusted at the accepted base (never the candidate tree) for the exact
/// `transition_id` (#2594). Any error is a denial.
pub(crate) fn verify_signed_transition_envelope(
    root: &Path,
    accepted_base_sha: &str,
    transition_id: &str,
    envelope: &[u8],
    ci_local: bool,
) -> bool {
    let Ok(keys) = load_trusted_signers(root, accepted_base_sha, ci_local) else {
        return false;
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    verify_signed_approval_record(&keys, envelope, transition_id, now).is_some()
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

/// Load trusted Ed25519 maintainer signer keys.
///
/// 1. Always checks `{base}:.decapod/repository-policy-signers.json` on the protected
///    base commit first. When present, only those pinned repository signers are trusted.
/// 2. In non-`ci_local` mode only, if the repository does not pin signers on base,
///    falls back to the machine-local maintainer signer trust store
///    (`~/.config/decapod/maintainer-signers.json`).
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
        github_issue_number: None,
        github_comment_id: None,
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

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitHubIssuePayload {
    pub(crate) number: u64,
    pub(crate) state: String,
    #[serde(default)]
    pub(crate) repository_url: Option<String>,
    #[serde(default)]
    pub(crate) html_url: Option<String>,
    #[serde(default)]
    pub(crate) pull_request: Option<serde_json::Value>,
    #[serde(default)]
    #[allow(dead_code)]
    pub(crate) user: Option<GitHubReviewUser>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GitHubIssueCommentPayload {
    pub(crate) id: u64,
    #[serde(default)]
    pub(crate) body: Option<String>,
    #[serde(default)]
    pub(crate) user: Option<GitHubReviewUser>,
    #[serde(default)]
    pub(crate) created_at: Option<String>,
    #[serde(default)]
    pub(crate) updated_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitHubIssueCommentIntent {
    Approve,
    Revoke,
}

fn classify_github_issue_comment_intent(
    body: &str,
    expected_tid_lower: &str,
) -> Option<GitHubIssueCommentIntent> {
    let lower = body.to_ascii_lowercase();
    if expected_tid_lower.len() != 64 || !lower.contains(expected_tid_lower) {
        return None;
    }
    const NEGATED_OR_REVOCATION_PHRASES: &[&str] = &[
        "not approve",
        "not approved",
        "do not approve",
        "don't approve",
        "cannot approve",
        "can't approve",
        "won't approve",
        "never approve",
        "unapprove",
        "unapproved",
        "disapprove",
        "disapproved",
        "revoke",
        "revoked",
        "rescind",
        "rescinded",
        "withdraw",
        "withdrawn",
    ];
    if NEGATED_OR_REVOCATION_PHRASES
        .iter()
        .any(|phrase| lower.contains(phrase))
    {
        return Some(GitHubIssueCommentIntent::Revoke);
    }
    let mut has_approve = false;
    let mut has_reject = false;
    for token in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        match token {
            "approve" | "approved" => has_approve = true,
            "reject" | "rejected" | "deny" | "denied" | "cancel" | "canceled" | "cancelled"
            | "veto" | "vetoed" => has_reject = true,
            _ => {}
        }
    }
    if has_approve {
        Some(GitHubIssueCommentIntent::Approve)
    } else if has_reject {
        Some(GitHubIssueCommentIntent::Revoke)
    } else {
        None
    }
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
            github_issue_number: None,
            github_comment_id: None,
        });
    }

    Err(DecapodError::ValidationError(format!(
        "GITHUB_PR_APPROVAL_NOT_FOUND: PR #{pr_number} has no live non-dismissed maintainer (ADMIN/MAINTAIN/WRITE) APPROVED review on exact commit '{}' referencing transition_id '{}'",
        subject.head_sha, subject.transition_id
    )))
}

/// Pure, fail-closed verifier for a zero-CLI pre-PR GitHub Issue maintainer
/// approval comment (#2882).
///
/// Requires:
/// - exact open non-PR GitHub Issue belonging to `slug`;
/// - a live (latest decisive comment per human maintainer is `Approve`, not
///   later revoked/rejected/negated), non-bot `User` commenter whose login is
///   not an agent handle and does not match `requesting_agent`;
/// - comment body contains the exact 64-hex `subject.transition_id` AND
///   explicit `approve`/`approved` intent (without negation/revocation);
/// - commenter holds `ADMIN`, `MAINTAIN`, or `WRITE` repository permission
///   verified via GitHub's collaborator permission API;
/// - live comment timestamp within bounded TTL (`DEFAULT_GITHUB_PR_APPROVAL_SECONDS`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_github_issue_comment_payload<F>(
    slug: &str,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    issue_number: u64,
    issue: &GitHubIssuePayload,
    comments: &[GitHubIssueCommentPayload],
    expected_comment_id: Option<u64>,
    requesting_agent: Option<&str>,
    mut fetch_permission: F,
    now: i64,
) -> Result<VerifiedReceiptDetails, DecapodError>
where
    F: FnMut(u64, &str) -> Result<String, DecapodError>,
{
    if issue_number == 0 || issue.number != issue_number {
        return Err(DecapodError::ValidationError(
            "GITHUB_ISSUE_APPROVAL_INVALID: issue number mismatch".into(),
        ));
    }
    if issue.pull_request.is_some() {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_ISSUE_APPROVAL_IS_PR: #{issue_number} is a pull request; use `--github-pr {issue_number}` instead of `--github-issue`"
        )));
    }
    if !issue.state.eq_ignore_ascii_case("open") {
        return Err(DecapodError::ValidationError(format!(
            "GITHUB_ISSUE_APPROVAL_INVALID: issue #{issue_number} must be open (observed state='{}')",
            issue.state
        )));
    }
    let slug_lower = slug.to_ascii_lowercase();
    if let Some(repo_url) = issue.repository_url.as_deref() {
        let expected_api = format!("https://api.github.com/repos/{slug_lower}");
        if !repo_url
            .trim_end_matches('/')
            .eq_ignore_ascii_case(&expected_api)
        {
            return Err(DecapodError::ValidationError(format!(
                "GITHUB_ISSUE_APPROVAL_INVALID: issue #{issue_number} repository_url '{repo_url}' does not match '{slug}'"
            )));
        }
    }
    if let Some(html_url) = issue.html_url.as_deref() {
        let expected_prefix = format!("https://github.com/{slug_lower}/issues/");
        if !html_url.to_ascii_lowercase().starts_with(&expected_prefix) {
            return Err(DecapodError::ValidationError(format!(
                "GITHUB_ISSUE_APPROVAL_INVALID: issue #{issue_number} html_url '{html_url}' does not match '{slug}'"
            )));
        }
    }

    let expected_tid_lower = subject.transition_id.to_ascii_lowercase();
    let requester_trimmed = requesting_agent
        .map(str::trim)
        .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("unknown"));

    // GitHub returns issue comments chronologically. Track each human
    // maintainer's latest decisive comment for this transition_id so a later
    // revocation/rejection supersedes an earlier approval.
    let mut latest_decisive_by_commenter: BTreeMap<
        u64,
        (&GitHubIssueCommentPayload, GitHubIssueCommentIntent),
    > = BTreeMap::new();
    for comment in comments {
        if comment.id == 0 {
            continue;
        }
        let Some(user) = comment.user.as_ref() else {
            continue;
        };
        let login = user.login.trim();
        if user.id == 0
            || login.is_empty()
            || user.user_type.as_deref() != Some("User")
            || is_disallowed_agent_principal_handle(login)
        {
            continue;
        }
        if let Some(req) = requester_trimmed
            && (req.eq_ignore_ascii_case(login)
                || req.eq_ignore_ascii_case(&format!("github:{login}")))
        {
            continue;
        }
        let Some(body) = comment.body.as_deref() else {
            continue;
        };
        if let Some(intent) = classify_github_issue_comment_intent(body, &expected_tid_lower) {
            latest_decisive_by_commenter.insert(user.id, (comment, intent));
        }
    }

    for (commenter_id, (comment, intent)) in latest_decisive_by_commenter {
        if intent != GitHubIssueCommentIntent::Approve
            || expected_comment_id.is_some_and(|id| id != comment.id)
        {
            continue;
        }
        let Some(issued_at) = comment
            .updated_at
            .as_deref()
            .or(comment.created_at.as_deref())
            .and_then(|timestamp| crate::core::time::parse_rfc3339(timestamp).ok())
            .map(|timestamp| timestamp.unix_timestamp())
        else {
            continue;
        };
        let expires_at = issued_at.saturating_add(DEFAULT_GITHUB_PR_APPROVAL_SECONDS);
        if issued_at > now || expires_at <= now {
            continue;
        }
        let login = comment
            .user
            .as_ref()
            .map(|u| u.login.trim())
            .unwrap_or_default();
        if login.is_empty() {
            continue;
        }
        let permission = fetch_permission(commenter_id, login)?;
        if !is_maintainer_github_permission(&permission) {
            continue;
        }
        let perm_upper = permission.trim().to_ascii_uppercase();
        let human_decision_maker = format!("github:{login}({perm_upper})");
        validate_human_authorizing_principal(
            &human_decision_maker,
            "github_issue_comment",
            requesting_agent,
        )?;
        let canonical_proof = serde_json::to_vec(&(
            "decapod.github-issue-transition-approval.v1",
            &slug_lower,
            issue_number,
            comment.id,
            commenter_id,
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
            human_decision_maker,
            authority_basis: "github_issue_comment".to_string(),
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
            github_pr_number: None,
            github_review_id: None,
            github_issue_number: Some(issue_number),
            github_comment_id: Some(comment.id),
        });
    }

    Err(DecapodError::ValidationError(format!(
        "GITHUB_ISSUE_APPROVAL_NOT_FOUND: issue #{issue_number} has no live non-revoked maintainer (ADMIN/MAINTAIN/WRITE) approval comment referencing exact transition_id '{}' with explicit approve/approved intent",
        subject.transition_id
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

/// Live pre-PR GitHub Issue maintainer approval verifier backed by authenticated `gh api` calls (#2882).
pub(crate) fn verify_github_issue_comment(
    root: &Path,
    subject: &ResolvedTransitionSubject,
    scope: &str,
    issue_number: u64,
    expected_comment_id: Option<u64>,
    requesting_agent: Option<&str>,
) -> Result<VerifiedReceiptDetails, DecapodError> {
    let remote_url = git_rev_text(root, &["remote", "get-url", "origin"])?;
    let slug = parse_github_repo_slug(&remote_url).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "GITHUB_ISSUE_APPROVAL_REPO_UNSUPPORTED: origin remote '{remote_url}' is not a canonical github.com repository"
        ))
    })?;
    if !subject.repo.eq_ignore_ascii_case(&slug) {
        return Err(DecapodError::ValidationError(
            "GITHUB_ISSUE_APPROVAL_REPO_MISMATCH: recorded decision belongs to another repository"
                .into(),
        ));
    }
    let issue: GitHubIssuePayload =
        gh_api_json(root, &format!("repos/{slug}/issues/{issue_number}"), &[])?;
    let pages: Vec<Vec<GitHubIssueCommentPayload>> = gh_api_json(
        root,
        &format!("repos/{slug}/issues/{issue_number}/comments?per_page=100"),
        &["--paginate", "--slurp"],
    )?;
    let comments: Vec<_> = pages.into_iter().flatten().collect();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    verify_github_issue_comment_payload(
        &slug,
        subject,
        scope,
        issue_number,
        &issue,
        &comments,
        expected_comment_id,
        requesting_agent,
        |commenter_id, login| {
            let payload: GitHubCollaboratorPermissionPayload = gh_api_json(
                root,
                &format!("repos/{slug}/collaborators/{login}/permission"),
                &[],
            )?;
            if payload.user.id != commenter_id {
                return Err(DecapodError::ValidationError(
                    "GITHUB_ISSUE_APPROVAL_IDENTITY_CHANGED: repository permission belongs to another account".into(),
                ));
            }
            Ok(payload.permission)
        },
        now,
    )
}

#[cfg(feature = "supabase-cloud")]
mod cloud {
    use super::*;
    use memoria_core::data_handler::{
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
        err: memoria_core::data_handler::DactylError,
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

    fn resolve_live_decision_with_connector(
        connector: &memoria_core::data_handler::CloudConnector,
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
        github_issue_number: None,
        github_comment_id: None,
    })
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
/// Verify and construct `VerifiedReceiptDetails` from a Darkmatter decision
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
                "CLOUD_POLICY_APPROVAL_NOT_FOUND: no live Darkmatter governance decision matched this exact candidate base, head, tree, and transition_id".into(),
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

/// Paths that can NEVER be retired via a Layer B contract transition (#2818):
/// manifest/script entrypoints (`package.json`), control-plane state (`.decapod/*`),
/// `.git/*`, and CI workflows.
pub(crate) fn is_forbidden_contract_transition_path(path: &str) -> bool {
    if !super::relative(path) || path.contains(':') || path.chars().any(char::is_control) {
        return true;
    }
    path == "package.json"
        || path == ".decapod"
        || path.starts_with(".decapod/")
        || path == ".git"
        || path.starts_with(".git/")
        || crate::core::init_reconciliation::is_workflow(path)
}

pub(crate) fn is_valid_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(crate) fn validate_transition_reason(reason: &str) -> Result<String, DecapodError> {
    let trimmed = reason.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_CONTRACT_TRANSITION_REASON_BYTES
        || trimmed.chars().any(char::is_control)
    {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_REASON_INVALID: non-empty reason (1..={MAX_CONTRACT_TRANSITION_REASON_BYTES} bytes, no control characters) is required"
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_retired_verifiers(
    entries: &[RetiredVerifierEntry],
    require_canonical_order: bool,
) -> Result<Vec<RetiredVerifierEntry>, DecapodError> {
    if entries.is_empty() || entries.len() > MAX_RETIRED_VERIFIERS {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_PATHS_INVALID: expected 1..={MAX_RETIRED_VERIFIERS} retired verifier entries"
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(entries.len());
    let mut prev_path: Option<&str> = None;
    for entry in entries {
        let path = entry.path.trim();
        if path != entry.path || is_forbidden_contract_transition_path(path) {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_FORBIDDEN_PATH: '{}' cannot be retired via a Layer B contract transition",
                entry.path
            )));
        }
        if !is_valid_sha256_digest(&entry.candidate_sha256) {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_DIGEST_INVALID: retired verifier '{}' requires lowercase sha256:<64-hex> candidate digest",
                entry.path
            )));
        }
        if !seen.insert(path.to_string()) {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_DUPLICATE_PATH: duplicate retired verifier path '{path}'"
            )));
        }
        if require_canonical_order
            && let Some(prev) = prev_path
            && path <= prev
        {
            return Err(DecapodError::ValidationError(
                "CONTRACT_TRANSITION_PATHS_UNSORTED: retired_verifiers must be strictly sorted by path".into(),
            ));
        }
        prev_path = Some(path);
        out.push(RetiredVerifierEntry {
            path: path.to_string(),
            candidate_sha256: entry.candidate_sha256.clone(),
        });
    }
    if !require_canonical_order {
        out.sort_by(|a, b| a.path.cmp(&b.path));
    }
    Ok(out)
}

/// Deterministic 64-hex SHA-256 transition ID binding exact `accepted_base_sha`,
/// sorted retired verifier `(path, candidate_sha256)` entries, and `reason` (#2818).
pub(crate) fn compute_contract_transition_id(
    accepted_base_sha: &str,
    retired_verifiers: &[RetiredVerifierEntry],
    reason: &str,
) -> Result<String, DecapodError> {
    let base = accepted_base_sha.trim().to_ascii_lowercase();
    if decode_hex::<20>(&base).is_none() {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_BASE_INVALID: accepted_base_sha must be a 40-hex commit SHA"
                .into(),
        ));
    }
    let normalized_entries = validate_retired_verifiers(retired_verifiers, false)?;
    let normalized_reason = validate_transition_reason(reason)?;
    let bytes = serde_json::to_vec(&(
        CONTRACT_TRANSITION_SCHEMA,
        &base,
        &normalized_entries,
        &normalized_reason,
    ))
    .map_err(|e| DecapodError::ValidationError(format!("serialization error: {e}")))?;
    Ok(format!("{:x}", Sha256::digest(&bytes)))
}

pub(crate) fn contract_transition_signing_message(
    key_id: &str,
    transition_id: &str,
    accepted_base_sha: &str,
    retired_verifiers: &[RetiredVerifierEntry],
    reason: &str,
    issued_at: i64,
    expires_at: i64,
) -> Result<Vec<u8>, DecapodError> {
    serde_json::to_vec(&(
        CONTRACT_TRANSITION_APPROVAL_SCHEMA,
        key_id,
        transition_id,
        accepted_base_sha,
        retired_verifiers,
        reason,
        issued_at,
        expires_at,
    ))
    .map_err(|e| DecapodError::ValidationError(format!("serialization error: {e}")))
}

fn is_disallowed_agent_principal_handle(handle: &str) -> bool {
    let lower = handle.trim().to_ascii_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "unknown" | "agent" | "bot" | "self" | "system" | "auto" | "decapod" | "cli"
        )
        || lower.starts_with("agent:")
        || lower.starts_with("agent-")
        || lower.starts_with("agent_")
        || lower.ends_with("-agent")
        || lower.ends_with("_agent")
        || lower.starts_with("bot:")
        || lower.starts_with("bot-")
        || lower.starts_with("bot_")
        || lower.ends_with("-bot")
        || lower.ends_with("_bot")
        || lower.starts_with("self:")
        || lower.starts_with("self-")
        || lower.starts_with("self_")
        || lower.starts_with("auto:")
        || lower.starts_with("auto-")
        || lower.starts_with("agy-")
        || lower.starts_with("agy_")
        || lower.starts_with("claude-")
        || lower.starts_with("claude_")
        || lower.starts_with("codex-")
        || lower.starts_with("codex_")
        || lower.starts_with("llm-")
        || lower.starts_with("assistant-")
}

/// Fail-closed validation that `authorizing_principal` and `authority_basis`
/// represent an independently authenticated human/owner authority and NEVER
/// an agent self-authorization (#2818).
pub(crate) fn validate_human_authorizing_principal(
    authorizing_principal: &str,
    authority_basis: &str,
    requesting_agent: Option<&str>,
) -> Result<(), DecapodError> {
    let principal = authorizing_principal.trim();
    if principal.is_empty() {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_SELF_APPROVAL_DENIED: authorizing_principal must be a verified non-empty human authority".into(),
        ));
    }
    let expected_prefix = match authority_basis {
        "ed25519_signed_receipt" => "ed25519:",
        "github_pr_review" | "github_issue_comment" => "github:",
        "cloud_governance_decision" => "cloud:",
        other => {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_AUTHORITY_INVALID: unsupported authority_basis '{other}'; require independently authenticated human authority (github_issue_comment, github_pr_review, cloud_governance_decision, or ed25519_signed_receipt)"
            )));
        }
    };
    let Some(rest) = principal.strip_prefix(expected_prefix) else {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_AUTHORITY_INVALID: authorizing_principal '{principal}' does not match authority_basis '{authority_basis}'"
        )));
    };
    let bare = rest.split('(').next().unwrap_or(rest).trim();
    if is_disallowed_agent_principal_handle(bare) {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SELF_APPROVAL_DENIED: authorizing_principal '{principal}' is not an admissible human/owner identity"
        )));
    }
    if authority_basis == "ed25519_signed_receipt"
        && (bare.len() > 64
            || !bare
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_AUTHORITY_INVALID: invalid Ed25519 key_id '{bare}'"
        )));
    }
    if let Some(agent) = requesting_agent
        .map(str::trim)
        .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case("unknown"))
        && (principal.eq_ignore_ascii_case(agent) || bare.eq_ignore_ascii_case(agent))
    {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SELF_APPROVAL_DENIED: requesting agent '{agent}' cannot self-authorize contract transition as '{principal}'"
        )));
    }
    Ok(())
}

/// Compute the exact `sha256:<64-hex>` digest of a regular tracked Git blob at `rev:relative_path`.
pub(crate) fn committed_blob_sha256(
    checkout_root: &Path,
    rev: &str,
    relative_path: &str,
) -> Result<String, DecapodError> {
    if is_forbidden_contract_transition_path(relative_path) {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_FORBIDDEN_PATH: '{relative_path}' is not an admissible verifier path"
        )));
    }
    let raw = git_object(
        checkout_root,
        &["ls-tree", "-z", rev, "--", relative_path],
    )
    .map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_GIT_UNAVAILABLE: could not inspect '{relative_path}' at '{rev}': {e}"
        ))
    })?;
    let mut records = raw.split(|b| *b == 0).filter(|r| !r.is_empty());
    let Some(record) = records.next() else {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_PATH_MISSING: '{relative_path}' does not exist as a tracked file at '{rev}'"
        )));
    };
    if records.next().is_some() {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_PATH_AMBIGUOUS: '{relative_path}' matched multiple tree entries at '{rev}'"
        )));
    }
    let text = std::str::from_utf8(record).map_err(|_| {
        DecapodError::ValidationError(
            "CONTRACT_TRANSITION_PATH_INVALID: non-UTF-8 tree entry".into(),
        )
    })?;
    let (header, entry_path) = text.split_once('\t').ok_or_else(|| {
        DecapodError::ValidationError(
            "CONTRACT_TRANSITION_PATH_INVALID: malformed tree entry".into(),
        )
    })?;
    if entry_path != relative_path {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_PATH_MISMATCH: expected '{relative_path}', found '{entry_path}'"
        )));
    }
    let mut parts = header.split_whitespace();
    let mode = parts.next().unwrap_or_default();
    let obj_type = parts.next().unwrap_or_default();
    let oid = parts.next().unwrap_or_default();
    if obj_type != "blob" || !matches!(mode, "100644" | "100755") || oid.is_empty() {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_NON_REGULAR_BLOB: '{relative_path}' at '{rev}' is not a regular file blob ({mode} {obj_type})"
        )));
    }
    let bytes = git_object(checkout_root, &["cat-file", "blob", oid]).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_BLOB_UNAVAILABLE: could not read blob for '{relative_path}' at '{rev}': {e}"
        ))
    })?;
    Ok(format!("sha256:{:x}", Sha256::digest(&bytes)))
}

/// Pure, fail-closed verification of a signed Ed25519 contract-transition
/// approval envelope against trusted maintainer signers, exact `accepted_base_sha`,
/// canonical `retired_verifiers`, non-empty `reason`, live TTL, and anti-self-approval.
pub(crate) fn verify_signed_contract_transition_record(
    keys: &[u8],
    envelope: &[u8],
    expected_base_sha: &str,
    requesting_agent: Option<&str>,
    now: i64,
) -> Result<SignedContractTransitionApproval, DecapodError> {
    use ring::signature::{ED25519, UnparsedPublicKey};

    if keys.len() > 32 * 1024 || envelope.len() > 16 * 1024 {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_ENVELOPE_TOO_LARGE: signers or approval envelope exceeds bound"
                .into(),
        ));
    }
    let signers = serde_json::from_slice::<Signers>(keys).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SIGNERS_INVALID: failed parsing trusted maintainer signers: {e}"
        ))
    })?;
    if signers.schema != SIGNERS_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SIGNERS_INVALID: unsupported signers schema '{}'",
            signers.schema
        )));
    }
    let approval =
        serde_json::from_slice::<SignedContractTransitionApproval>(envelope).map_err(|e| {
            DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_ENVELOPE_INVALID: failed parsing contract-transition approval: {e}"
            ))
        })?;
    if approval.schema != CONTRACT_TRANSITION_APPROVAL_SCHEMA {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SCHEMA_INVALID: expected '{CONTRACT_TRANSITION_APPROVAL_SCHEMA}', got '{}'",
            approval.schema
        )));
    }
    let expected_base = expected_base_sha.trim().to_ascii_lowercase();
    if !approval
        .accepted_base_sha
        .eq_ignore_ascii_case(&expected_base)
    {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_BASE_MISMATCH: approval accepted_base_sha '{}' != current accepted base '{expected_base}'",
            approval.accepted_base_sha
        )));
    }
    let principal = format!("ed25519:{}", approval.key_id);
    validate_human_authorizing_principal(&principal, "ed25519_signed_receipt", requesting_agent)?;
    let normalized_entries = validate_retired_verifiers(&approval.retired_verifiers, true)?;
    let normalized_reason = validate_transition_reason(&approval.reason)?;
    if normalized_reason != approval.reason {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_REASON_INVALID: reason must be trimmed without leading/trailing whitespace".into(),
        ));
    }
    let expected_tid =
        compute_contract_transition_id(&expected_base, &normalized_entries, &normalized_reason)?;
    if !approval.transition_id.eq_ignore_ascii_case(&expected_tid) {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_ID_MISMATCH: approval transition_id '{}' != expected '{expected_tid}'",
            approval.transition_id
        )));
    }
    if approval.issued_at > now
        || approval.expires_at <= now
        || approval.expires_at.saturating_sub(approval.issued_at) > MAX_APPROVAL_SECONDS
    {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_EXPIRED: contract-transition approval is not live or exceeds maximum 86400s TTL".into(),
        ));
    }
    let pubkey_hex = signers.keys.get(&approval.key_id).ok_or_else(|| {
        DecapodError::ValidationError(format_untrusted_signer_diagnostic(
            &approval.key_id,
            &signers,
        ))
    })?;
    let pubkey = decode_hex::<32>(pubkey_hex).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SIGNERS_INVALID: key_id '{}' is not a valid 32-byte hex Ed25519 key",
            approval.key_id
        ))
    })?;
    let signature = decode_hex::<64>(&approval.signature).ok_or_else(|| {
        DecapodError::ValidationError(
            "CONTRACT_TRANSITION_SIGNATURE_INVALID: signature must be 64-byte hex".into(),
        )
    })?;
    let message = contract_transition_signing_message(
        &approval.key_id,
        &approval.transition_id,
        &approval.accepted_base_sha,
        &approval.retired_verifiers,
        &approval.reason,
        approval.issued_at,
        approval.expires_at,
    )?;
    UnparsedPublicKey::new(&ED25519, pubkey)
        .verify(&message, &signature)
        .map_err(|_| {
            DecapodError::ValidationError(
                "CONTRACT_TRANSITION_SIGNATURE_INVALID: Ed25519 signature verification failed"
                    .into(),
            )
        })?;
    Ok(approval)
}

/// Fail-closed verification of a signed contract-transition envelope against
/// accepted-base (or local outside CI) trusted signers AND live candidate blob
/// SHA-256 digests at `expected_head_sha` (#2818).
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_signed_contract_transition_envelope(
    root: &Path,
    expected_base_sha: &str,
    expected_head_sha: &str,
    envelope: &[u8],
    requesting_agent: Option<&str>,
    ci_local: bool,
    now: i64,
) -> Result<(VerifiedReceiptDetails, DualRootContractTransitionPayload), DecapodError> {
    let keys = load_trusted_signers(root, expected_base_sha, ci_local)
        .map_err(|e| DecapodError::ValidationError(format!("{e}")))?;
    let approval = verify_signed_contract_transition_record(
        &keys,
        envelope,
        expected_base_sha,
        requesting_agent,
        now,
    )?;
    for entry in &approval.retired_verifiers {
        let actual_sha = committed_blob_sha256(root, expected_head_sha, &entry.path)?;
        if actual_sha != entry.candidate_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_DIGEST_MISMATCH: candidate replacement '{}' sha256 '{}' != approved '{}'",
                entry.path, actual_sha, entry.candidate_sha256
            )));
        }
    }
    let tree_oid = git_rev_text(
        root,
        &[
            "rev-parse",
            "--verify",
            &format!("{expected_head_sha}^{{tree}}"),
        ],
    )?;
    let repo = resolve_repo_label(root);
    let receipt_digest = format!("sha256:{:x}", Sha256::digest(envelope));
    let envelope_str = String::from_utf8(envelope.to_vec()).map_err(|_| {
        DecapodError::ValidationError(
            "CONTRACT_TRANSITION_ENVELOPE_INVALID: signed receipt must be valid UTF-8 JSON".into(),
        )
    })?;
    let payload = DualRootContractTransitionPayload {
        schema: CONTRACT_TRANSITION_SCHEMA.to_string(),
        accepted_base_sha: approval.accepted_base_sha.to_ascii_lowercase(),
        retired_verifiers: approval.retired_verifiers,
        reason: approval.reason,
    };
    let details = VerifiedReceiptDetails {
        human_decision_maker: format!("ed25519:{}", approval.key_id),
        authority_basis: "ed25519_signed_receipt".to_string(),
        repo,
        base_sha: expected_base_sha.to_ascii_lowercase(),
        head_sha: expected_head_sha.to_ascii_lowercase(),
        tree_oid,
        transition_id: approval.transition_id.to_ascii_lowercase(),
        scope: CONTRACT_TRANSITION_SCOPE.to_string(),
        issued_at_epoch: approval.issued_at,
        expires_at_epoch: approval.expires_at,
        receipt_digest,
        signed_envelope_json: Some(envelope_str),
        cloud_decision_id: None,
        github_pr_number: None,
        github_review_id: None,
        github_issue_number: None,
        github_comment_id: None,
    };
    Ok((details, payload))
}

/// Read-only preparation of a Layer B contract-transition subject for the
/// current checkout (`accepted_base_sha`, `candidate_head_sha`, exact replacement
/// file SHA-256 digests, and deterministic `transition_id`). Grants no authority.
pub(crate) fn prepare_contract_transition_subject(
    root: &Path,
    paths: &[String],
    reason: &str,
) -> Result<PreparedContractTransitionSubject, DecapodError> {
    if paths.is_empty() || paths.len() > MAX_RETIRED_VERIFIERS {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_PATHS_INVALID: specify 1..={MAX_RETIRED_VERIFIERS} retired verifier --path values"
        )));
    }
    let normalized_reason = validate_transition_reason(reason)?;
    let branch = crate::core::workspace::resolve_base_branch(root, None);
    let base_ref = crate::core::workspace::base_ref_for_branch(root, &branch).ok_or_else(|| {
        DecapodError::ValidationError(format!(
            "POLICY_APPROVAL_BASE_UNAVAILABLE: could not resolve accepted base ref for branch '{branch}'"
        ))
    })?;
    let base_sha = git_rev_text(
        root,
        &["rev-parse", "--verify", &format!("{base_ref}^{{commit}}")],
    )?
    .to_ascii_lowercase();
    let head_sha =
        git_rev_text(root, &["rev-parse", "--verify", "HEAD^{commit}"])?.to_ascii_lowercase();
    let tree_oid = git_rev_text(
        root,
        &["rev-parse", "--verify", &format!("{head_sha}^{{tree}}")],
    )?;
    let repo = resolve_repo_label(root);

    let mut unique_paths = std::collections::BTreeSet::new();
    for raw in paths {
        let clean = raw.trim().strip_prefix("./").unwrap_or(raw.trim());
        if is_forbidden_contract_transition_path(clean) {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_FORBIDDEN_PATH: '{raw}' cannot be retired via a Layer B contract transition"
            )));
        }
        unique_paths.insert(clean.to_string());
    }
    let mut retired_verifiers = Vec::with_capacity(unique_paths.len());
    for path in unique_paths {
        let base_sha256 = committed_blob_sha256(root, &base_sha, &path).map_err(|_| {
            DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_BASE_PATH_MISSING: '{path}' is not a regular tracked verifier at accepted base '{base_sha}'"
            ))
        })?;
        let cand_sha256 = committed_blob_sha256(root, &head_sha, &path).map_err(|_| {
            DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_CANDIDATE_PATH_MISSING: '{path}' must exist as a regular replacement file at HEAD '{head_sha}'"
            ))
        })?;
        if base_sha256 == cand_sha256 {
            return Err(DecapodError::ValidationError(format!(
                "CONTRACT_TRANSITION_PATH_UNCHANGED: '{path}' is identical between accepted base and HEAD"
            )));
        }
        retired_verifiers.push(RetiredVerifierEntry {
            path,
            candidate_sha256: cand_sha256,
        });
    }
    let transition_id =
        compute_contract_transition_id(&base_sha, &retired_verifiers, &normalized_reason)?;
    Ok(PreparedContractTransitionSubject {
        schema: CONTRACT_TRANSITION_SCHEMA.to_string(),
        scope: CONTRACT_TRANSITION_SCOPE.to_string(),
        repo,
        transition_id,
        accepted_base_sha: base_sha,
        candidate_head_sha: head_sha,
        tree_oid,
        retired_verifiers,
        reason: normalized_reason,
        approval_schema: CONTRACT_TRANSITION_APPROVAL_SCHEMA.to_string(),
    })
}

/// Parse an Ed25519 PKCS#8 DER private key, accepting strict PKCS#8 v2 (83-byte)
/// envelopes first and falling back to `from_pkcs8_maybe_unchecked` strictly for
/// standard 48-byte RFC 5208 / RFC 8410 PKCS#8 v1 Ed25519 DER keys (e.g. OpenSSL)
/// whose derived public key is then verified against the enrolled signer store (#2867).
fn load_ed25519_pkcs8_keypair(
    key_bytes: &[u8],
) -> Result<ring::signature::Ed25519KeyPair, DecapodError> {
    use ring::signature::Ed25519KeyPair;
    if let Ok(kp) = Ed25519KeyPair::from_pkcs8(key_bytes) {
        return Ok(kp);
    }
    if key_bytes.len() == 48
        && let Ok(kp) = Ed25519KeyPair::from_pkcs8_maybe_unchecked(key_bytes)
    {
        return Ok(kp);
    }
    Err(DecapodError::ValidationError(
        "CONTRACT_TRANSITION_KEY_INVALID: --private-key must be a valid Ed25519 PKCS#8 DER file (v2 or 48-byte v1)".into(),
    ))
}

/// Human/owner offline signing helper for a Layer B contract transition (#2818).
/// Strictly rejects keys inside the repository checkout, rejects agent/self
/// principals, and verifies the signing key already matches the trusted
/// maintainer signer store (`{accepted_base}:.decapod/repository-policy-signers.json`
/// or `~/.config/decapod/maintainer-signers.json`).
pub(crate) fn sign_contract_transition_envelope(
    root: &Path,
    key_id: &str,
    private_key_path: &Path,
    paths: &[String],
    reason: &str,
    expires_in_seconds: u64,
    active_caller: Option<&str>,
) -> Result<SignedContractTransitionApproval, DecapodError> {
    use ring::signature::KeyPair;

    if !(60..=MAX_APPROVAL_SECONDS as u64).contains(&expires_in_seconds) {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_EXPIRY_INVALID: require 60..={MAX_APPROVAL_SECONDS} seconds"
        )));
    }
    let key_id = key_id.trim();
    if let Some(caller) = active_caller
        .map(str::trim)
        .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("unknown"))
        && is_disallowed_agent_principal_handle(caller)
    {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SELF_APPROVAL_DENIED: refusing contract-transition signing from agent caller '{caller}'; a human maintainer must sign outside agent sessions"
        )));
    }
    validate_human_authorizing_principal(
        &format!("ed25519:{key_id}"),
        "ed25519_signed_receipt",
        active_caller,
    )?;

    let canonical_root = root.canonicalize().map_err(DecapodError::IoError)?;
    let canonical_key = private_key_path
        .canonicalize()
        .map_err(DecapodError::IoError)?;
    if canonical_key.starts_with(&canonical_root) {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_UNSAFE_KEY_PATH: maintainer private key must reside strictly outside the repository checkout".into(),
        ));
    }
    if let Ok(common_git) = git_rev_text(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ) && let Ok(canonical_git) = PathBuf::from(common_git).canonicalize()
        && canonical_key.starts_with(&canonical_git)
    {
        return Err(DecapodError::ValidationError(
            "CONTRACT_TRANSITION_UNSAFE_KEY_PATH: maintainer private key must reside strictly outside Git metadata".into(),
        ));
    }

    let key_bytes = read_bounded_regular_file(private_key_path, 4096)?;
    let keypair = load_ed25519_pkcs8_keypair(&key_bytes)?;

    let subject = prepare_contract_transition_subject(root, paths, reason)?;
    let trusted_keys_bytes = load_trusted_signers(root, &subject.accepted_base_sha, false)
        .map_err(|e| {
            DecapodError::ValidationError(format!(
                "{e}. Prefer zero-CLI human approval via `--github-issue <ISSUE_NUMBER>` (pre-PR) / `--github-pr <PR>` / `--cloud-decision-id <UUID>`, or run `decapod govern policy maintainer-signer init --key-id {key_id}` as a human maintainer (with DECAPOD_AGENT_ID unset) to enroll an external 0600 Ed25519 key."
            ))
        })?;
    let signers = serde_json::from_slice::<Signers>(&trusted_keys_bytes).map_err(|e| {
        DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_SIGNERS_INVALID: failed parsing trusted signers: {e}"
        ))
    })?;
    let expected_pub = signers.keys.get(key_id).ok_or_else(|| {
        DecapodError::ValidationError(format_untrusted_signer_diagnostic(key_id, &signers))
    })?;
    let actual_pub: String = keypair
        .public_key()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !expected_pub.eq_ignore_ascii_case(&actual_pub) {
        return Err(DecapodError::ValidationError(format!(
            "CONTRACT_TRANSITION_KEY_MISMATCH: --private-key public key does not match trusted signer '{key_id}'"
        )));
    }

    let issued_at = time::OffsetDateTime::now_utc().unix_timestamp();
    let expires_at = issued_at.saturating_add(expires_in_seconds as i64);
    let message = contract_transition_signing_message(
        key_id,
        &subject.transition_id,
        &subject.accepted_base_sha,
        &subject.retired_verifiers,
        &subject.reason,
        issued_at,
        expires_at,
    )?;
    let sig_hex: String = keypair
        .sign(&message)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(SignedContractTransitionApproval {
        schema: CONTRACT_TRANSITION_APPROVAL_SCHEMA.to_string(),
        key_id: key_id.to_string(),
        transition_id: subject.transition_id,
        accepted_base_sha: subject.accepted_base_sha,
        retired_verifiers: subject.retired_verifiers,
        reason: subject.reason,
        issued_at,
        expires_at,
        signature: sig_hex,
    })
}

/// Load a signed contract-transition receipt from inline JSON or a bounded regular file
/// and verify it fail-closed against trusted signers and live candidate blobs (#2818).
pub(crate) fn verify_signed_contract_transition_input(
    root: &Path,
    expected_base_sha: &str,
    expected_head_sha: &str,
    receipt_arg: &str,
    requesting_agent: Option<&str>,
    ci_local: bool,
) -> Result<(VerifiedReceiptDetails, DualRootContractTransitionPayload), DecapodError> {
    let trimmed = receipt_arg.trim();
    let envelope_bytes = if trimmed.starts_with('{') {
        if trimmed.len() > 16 * 1024 {
            return Err(DecapodError::ValidationError(
                "CONTRACT_TRANSITION_ENVELOPE_TOO_LARGE: signed receipt exceeds 16384 bytes".into(),
            ));
        }
        trimmed.as_bytes().to_vec()
    } else {
        read_bounded_regular_file(Path::new(trimmed), 16 * 1024)?
    };
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    verify_signed_contract_transition_envelope(
        root,
        expected_base_sha,
        expected_head_sha,
        &envelope_bytes,
        requesting_agent,
        ci_local,
        now,
    )
}

fn format_untrusted_signer_diagnostic(key_id: &str, signers: &Signers) -> String {
    if !signers.webauthn_keys.is_empty() {
        let webauthn_ids: Vec<&str> = signers.webauthn_keys.keys().map(String::as_str).collect();
        let ed25519_ids: Vec<&str> = signers.keys.keys().map(String::as_str).collect();
        return format!(
            "CONTRACT_TRANSITION_UNTRUSTED_SIGNER: key_id '{key_id}' is not present in trusted Ed25519 maintainer 'keys' (enrolled Ed25519 keys: {:?}; found {} WebAuthn passkey(s) in 'webauthn_keys': {:?}, which cannot sign offline PKCS#8 Ed25519 receipts directly). Prefer zero-CLI human approval via `--github-issue <ISSUE_NUMBER>` (pre-PR) / `--github-pr` / `--cloud-decision-id`, or enroll an external 0600 Ed25519 maintainer key via `decapod govern policy maintainer-signer init --key-id {key_id}` (preserving existing webauthn_keys).",
            ed25519_ids,
            webauthn_ids.len(),
            webauthn_ids
        );
    }
    format!(
        "CONTRACT_TRANSITION_UNTRUSTED_SIGNER: key_id '{key_id}' is not present in trusted maintainer signers. Run `decapod govern policy maintainer-signer init --key-id {key_id}` as a human maintainer (with DECAPOD_AGENT_ID unset) to enroll an external 0600 Ed25519 key."
    )
}

fn default_maintainer_private_key_path(key_id: &str) -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join(format!("decapod/keys/{key_id}.pk8.der")));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(format!(".config/decapod/keys/{key_id}.pk8.der")))
}

fn canonicalize_existing_ancestor_path(path: &Path) -> Result<PathBuf, DecapodError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(DecapodError::IoError)?
            .join(path)
    };
    let mut suffix = Vec::new();
    let mut cursor = abs.as_path();
    while !cursor.exists() {
        let Some(name) = cursor.file_name() else {
            break;
        };
        suffix.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            break;
        };
        cursor = parent;
    }
    let mut resolved = cursor.canonicalize().map_err(DecapodError::IoError)?;
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn ensure_path_outside_repo(path: &Path, repo_root: Option<&Path>) -> Result<(), DecapodError> {
    let Some(root) = repo_root else {
        return Ok(());
    };
    let canonical_target = canonicalize_existing_ancestor_path(path)?;
    let canonical_root = root.canonicalize().map_err(DecapodError::IoError)?;
    if canonical_target.starts_with(&canonical_root) {
        return Err(DecapodError::ValidationError(format!(
            "MAINTAINER_SIGNER_UNSAFE_KEY_PATH: private key path '{}' must reside strictly outside repository checkout '{}'",
            path.display(),
            canonical_root.display()
        )));
    }
    if let Ok(common_git) = git_rev_text(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ) && let Ok(canonical_git) = PathBuf::from(common_git).canonicalize()
        && canonical_target.starts_with(&canonical_git)
    {
        return Err(DecapodError::ValidationError(format!(
            "MAINTAINER_SIGNER_UNSAFE_KEY_PATH: private key path '{}' must reside strictly outside Git metadata '{}'",
            path.display(),
            canonical_git.display()
        )));
    }
    Ok(())
}

fn write_regular_file_atomic_no_follow(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    dir_mode: u32,
    allow_overwrite: bool,
) -> Result<(), DecapodError> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(dir_mode));
        }
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(DecapodError::ValidationError(format!(
                    "MAINTAINER_SIGNER_UNSAFE_PATH: refusing symlink or non-regular file at '{}'",
                    path.display()
                )));
            }
            if !allow_overwrite {
                return Err(DecapodError::ValidationError(format!(
                    "MAINTAINER_SIGNER_KEY_EXISTS: '{}' already exists (pass --force to rotate/overwrite)",
                    path.display()
                )));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(DecapodError::IoError(err)),
    }
    let tmp_name = format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("signer"),
        std::process::id()
    );
    let tmp_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(tmp_name);
    let _ = std::fs::remove_file(&tmp_path);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(&tmp_path).map_err(DecapodError::IoError)?;
    file.write_all(bytes).map_err(DecapodError::IoError)?;
    file.sync_all().map_err(DecapodError::IoError)?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(mode))
            .map_err(DecapodError::IoError)?;
    }
    std::fs::rename(&tmp_path, path).map_err(DecapodError::IoError)?;
    Ok(())
}

/// Result returned by `decapod govern policy maintainer-signer init` (#2867).
/// Never includes private key bytes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintainerSignerInitResult {
    pub schema: String,
    pub key_id: String,
    pub public_key_hex: String,
    pub private_key_path: PathBuf,
    pub signers_file_path: PathBuf,
    pub preserved_webauthn_key_ids: Vec<String>,
    pub next_steps: Vec<String>,
}

/// Read-only status report returned by `decapod govern policy maintainer-signer status` (#2867).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaintainerSignerStatusReport {
    pub schema: String,
    pub repo_signers_path: Option<PathBuf>,
    pub local_signers_path: Option<PathBuf>,
    pub repo_ed25519_key_ids: Vec<String>,
    pub local_ed25519_key_ids: Vec<String>,
    pub local_webauthn_key_ids: Vec<String>,
    pub ed25519_signing_ready: bool,
    pub guidance: String,
}

/// Maintainer-only guided Ed25519 key enrollment (#2867).
/// Strictly rejects agent callers (`DECAPOD_AGENT_ID` set or agent-prefixed `key_id`),
/// writes an external `0600` PKCS#8 DER private key strictly outside the repository,
/// and registers the raw 64-hex Ed25519 public key into `~/.config/decapod/maintainer-signers.json`
/// (or `.decapod/repository-policy-signers.json` with `--repo-signers`) while preserving
/// existing `keys` and `webauthn_keys` entries untouched.
pub(crate) fn init_maintainer_ed25519_signer(
    repo_root: Option<&Path>,
    key_id: &str,
    private_key_out: Option<&Path>,
    signers_file: Option<&Path>,
    repo_signers: bool,
    force: bool,
) -> Result<MaintainerSignerInitResult, DecapodError> {
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    if let Some(agent_env) = std::env::var_os("DECAPOD_AGENT_ID")
        && !agent_env.to_string_lossy().trim().is_empty()
    {
        return Err(DecapodError::ValidationError(format!(
            "MAINTAINER_SIGNER_AGENT_CALLER_DENIED: refusing maintainer signer enrollment while DECAPOD_AGENT_ID='{}' is set; a human maintainer must run `unset DECAPOD_AGENT_ID && decapod govern policy maintainer-signer init --key-id <human-id>` outside agent sessions",
            agent_env.to_string_lossy().trim()
        )));
    }
    let key_id = key_id.trim();
    validate_human_authorizing_principal(
        &format!("ed25519:{key_id}"),
        "ed25519_signed_receipt",
        None,
    )
    .map_err(|e| {
        DecapodError::ValidationError(format!(
            "MAINTAINER_SIGNER_AGENT_CALLER_DENIED: invalid maintainer key_id '{key_id}': {e}"
        ))
    })?;

    let private_key_path = match private_key_out {
        Some(p) => p.to_path_buf(),
        None => default_maintainer_private_key_path(key_id).ok_or_else(|| {
            DecapodError::ValidationError(
                "MAINTAINER_SIGNER_PATH_UNAVAILABLE: could not resolve ~/.config/decapod/keys/ (set HOME, XDG_CONFIG_HOME, or --private-key-out)".into(),
            )
        })?,
    };
    ensure_path_outside_repo(&private_key_path, repo_root)?;

    let signers_path = if repo_signers {
        let root = repo_root.ok_or_else(|| {
            DecapodError::ValidationError(
                "MAINTAINER_SIGNER_REPO_REQUIRED: --repo-signers requires running inside a Decapod repository checkout".into(),
            )
        })?;
        root.join(SIGNERS_PATH)
    } else if let Some(explicit) = signers_file {
        explicit.to_path_buf()
    } else {
        local_maintainer_signers_path().ok_or_else(|| {
            DecapodError::ValidationError(
                "MAINTAINER_SIGNER_PATH_UNAVAILABLE: could not resolve ~/.config/decapod/maintainer-signers.json (set HOME, XDG_CONFIG_HOME, or --signers-file)".into(),
            )
        })?
    };

    let mut signers = if signers_path.exists() {
        let raw = read_bounded_regular_file(&signers_path, 32 * 1024)?;
        let parsed = serde_json::from_slice::<Signers>(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MAINTAINER_SIGNER_STORE_INVALID: failed parsing '{}': {e}",
                signers_path.display()
            ))
        })?;
        if parsed.schema != SIGNERS_SCHEMA {
            return Err(DecapodError::ValidationError(format!(
                "MAINTAINER_SIGNER_STORE_INVALID: unsupported schema '{}' in '{}'",
                parsed.schema,
                signers_path.display()
            )));
        }
        parsed
    } else {
        Signers {
            schema: SIGNERS_SCHEMA.to_string(),
            keys: BTreeMap::new(),
            webauthn_keys: BTreeMap::new(),
        }
    };

    if signers.keys.contains_key(key_id) && !force {
        return Err(DecapodError::ValidationError(format!(
            "MAINTAINER_SIGNER_KEY_ID_EXISTS: key_id '{key_id}' is already enrolled in '{}' (pass --force to rotate)",
            signers_path.display()
        )));
    }

    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| {
        DecapodError::ValidationError(
            "MAINTAINER_SIGNER_KEYGEN_FAILED: failed generating Ed25519 PKCS#8 keypair".into(),
        )
    })?;
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| {
        DecapodError::ValidationError(
            "MAINTAINER_SIGNER_KEYGEN_FAILED: generated PKCS#8 bytes failed verification".into(),
        )
    })?;
    let public_key_hex: String = keypair
        .public_key()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    write_regular_file_atomic_no_follow(&private_key_path, pkcs8.as_ref(), 0o600, 0o700, force)?;

    signers
        .keys
        .insert(key_id.to_string(), public_key_hex.clone());
    let encoded_signers = serde_json::to_vec_pretty(&signers)
        .map_err(|e| DecapodError::ValidationError(e.to_string()))?;
    let store_mode = if repo_signers { 0o644 } else { 0o600 };
    let store_dir_mode = if repo_signers { 0o755 } else { 0o700 };
    write_regular_file_atomic_no_follow(
        &signers_path,
        &encoded_signers,
        store_mode,
        store_dir_mode,
        true,
    )?;

    let preserved_webauthn_key_ids: Vec<String> = signers.webauthn_keys.keys().cloned().collect();
    let mut next_steps = vec![format!(
        "Sign a Layer B contract transition offline: decapod govern policy contract-transition sign --key-id {key_id} --private-key {} --path <retired-verifier-path> --reason \"<reason>\" --output /tmp/transition-receipt.json",
        private_key_path.display()
    )];
    if repo_signers {
        next_steps.push(
            "Commit and merge .decapod/repository-policy-signers.json onto the protected base branch before relying on repository-pinned signer verification."
                .to_string(),
        );
    }
    Ok(MaintainerSignerInitResult {
        schema: "decapod.maintainer-signer-init.v1".to_string(),
        key_id: key_id.to_string(),
        public_key_hex,
        private_key_path,
        signers_file_path: signers_path,
        preserved_webauthn_key_ids,
        next_steps,
    })
}

/// Strictly read-only inspection of enrolled maintainer Ed25519 & WebAuthn signer keys (#2867).
pub(crate) fn inspect_maintainer_signers_status(
    repo_root: Option<&Path>,
    signers_file: Option<&Path>,
) -> Result<MaintainerSignerStatusReport, DecapodError> {
    let parse_store = |path: &Path| -> Result<Option<Signers>, DecapodError> {
        if !path.exists() {
            return Ok(None);
        }
        let raw = read_bounded_regular_file(path, 32 * 1024)?;
        let parsed = serde_json::from_slice::<Signers>(&raw).map_err(|e| {
            DecapodError::ValidationError(format!(
                "MAINTAINER_SIGNER_STORE_INVALID: failed parsing '{}': {e}",
                path.display()
            ))
        })?;
        Ok(Some(parsed))
    };

    let repo_signers_path = repo_root
        .map(|r| r.join(SIGNERS_PATH))
        .filter(|p| p.exists());
    let repo_ed25519_key_ids = match &repo_signers_path {
        Some(p) => parse_store(p)?
            .map(|s| s.keys.keys().cloned().collect())
            .unwrap_or_default(),
        None => Vec::new(),
    };

    let local_signers_path = signers_file
        .map(Path::to_path_buf)
        .or_else(local_maintainer_signers_path);
    let (local_ed25519_key_ids, local_webauthn_key_ids) = match &local_signers_path {
        Some(p) => match parse_store(p)? {
            Some(s) => (
                s.keys.keys().cloned().collect(),
                s.webauthn_keys.keys().cloned().collect(),
            ),
            None => (Vec::new(), Vec::new()),
        },
        None => (Vec::new(), Vec::new()),
    };

    let ed25519_signing_ready =
        !repo_ed25519_key_ids.is_empty() || !local_ed25519_key_ids.is_empty();
    let guidance = if ed25519_signing_ready {
        "Ed25519 maintainer signer(s) enrolled and ready for `decapod govern policy contract-transition sign`.".to_string()
    } else if !local_webauthn_key_ids.is_empty() {
        format!(
            "Found {} WebAuthn passkey(s) ({:?}) in local maintainer-signers.json, but 'keys' (Ed25519) is empty. Prefer zero-CLI pre-PR approval via `--github-issue <ISSUE_NUMBER>` / `--github-pr` / `--cloud-decision-id`, or run `unset DECAPOD_AGENT_ID && decapod govern policy maintainer-signer init --key-id <human-id>` as a human maintainer to enroll an external 0600 Ed25519 key (existing webauthn_keys are preserved).",
            local_webauthn_key_ids.len(),
            local_webauthn_key_ids
        )
    } else {
        "No Ed25519 maintainer signers enrolled. Run `unset DECAPOD_AGENT_ID && decapod govern policy maintainer-signer init --key-id <human-id>` as a human maintainer to enroll an external 0600 Ed25519 key.".to_string()
    };

    Ok(MaintainerSignerStatusReport {
        schema: "decapod.maintainer-signer-status.v1".to_string(),
        repo_signers_path,
        local_signers_path,
        repo_ed25519_key_ids,
        local_ed25519_key_ids,
        local_webauthn_key_ids,
        ed25519_signing_ready,
        guidance,
    })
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

    #[test]
    fn contract_transition_signature_enforces_exact_tuple_and_rejects_self_approval_2818() {
        let issuer = Ed25519KeyPair::from_seed_unchecked(&[11; 32]).unwrap();
        let stranger = Ed25519KeyPair::from_seed_unchecked(&[12; 32]).unwrap();
        let agent_key = Ed25519KeyPair::from_seed_unchecked(&[13; 32]).unwrap();
        let keys = serde_json::to_vec(&json!({
            "schema": SIGNERS_SCHEMA,
            "keys": {
                "owner-alice": hex(issuer.public_key().as_ref()),
                "agent-worker": hex(agent_key.public_key().as_ref()),
                "coder-1": hex(agent_key.public_key().as_ref())
            }
        }))
        .unwrap();
        let base_sha = "a".repeat(40);
        let stale_base = "b".repeat(40);
        let entry = RetiredVerifierEntry {
            path: "tests/widget_contract.test.mjs".into(),
            candidate_sha256: format!("sha256:{}", "c".repeat(64)),
        };
        let reason = "Owner authorized breaking UI sign-in gate contract transition";
        let make_envelope = |signer: &Ed25519KeyPair,
                             key_id: &str,
                             base: &str,
                             verifiers: &[RetiredVerifierEntry],
                             why: &str,
                             issued: i64,
                             expires: i64| {
            let tid = compute_contract_transition_id(base, verifiers, why)
                .unwrap_or_else(|_| "0".repeat(64));
            let msg = contract_transition_signing_message(
                key_id, &tid, base, verifiers, why, issued, expires,
            )
            .unwrap();
            serde_json::to_vec(&SignedContractTransitionApproval {
                schema: CONTRACT_TRANSITION_APPROVAL_SCHEMA.into(),
                key_id: key_id.into(),
                transition_id: tid,
                accepted_base_sha: base.into(),
                retired_verifiers: verifiers.to_vec(),
                reason: why.into(),
                issued_at: issued,
                expires_at: expires,
                signature: hex(signer.sign(&msg).as_ref()),
            })
            .unwrap()
        };

        // 1. Valid owner-authorized exact-tuple approval succeeds.
        let valid = make_envelope(
            &issuer,
            "owner-alice",
            &base_sha,
            std::slice::from_ref(&entry),
            reason,
            100,
            200,
        );
        let verified = verify_signed_contract_transition_record(
            &keys,
            &valid,
            &base_sha,
            Some("coder-1"),
            150,
        )
        .unwrap();
        assert_eq!(verified.key_id, "owner-alice");
        assert_eq!(verified.retired_verifiers, vec![entry.clone()]);

        // 2. Agent self-authorization (agent-prefixed key_id or matching requesting_agent) fails closed.
        let agent_prefixed = make_envelope(
            &agent_key,
            "agent-worker",
            &base_sha,
            std::slice::from_ref(&entry),
            reason,
            100,
            200,
        );
        let err = verify_signed_contract_transition_record(
            &keys,
            &agent_prefixed,
            &base_sha,
            Some("other-agent"),
            150,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED"),
            "err={err}"
        );

        let same_as_requester = make_envelope(
            &agent_key,
            "coder-1",
            &base_sha,
            std::slice::from_ref(&entry),
            reason,
            100,
            200,
        );
        let err = verify_signed_contract_transition_record(
            &keys,
            &same_as_requester,
            &base_sha,
            Some("coder-1"),
            150,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("CONTRACT_TRANSITION_SELF_APPROVAL_DENIED"),
            "err={err}"
        );

        // Unauthenticated authority_basis is unconditionally rejected.
        assert!(
            validate_human_authorizing_principal("human:alice", "manual_override", None)
                .unwrap_err()
                .to_string()
                .contains("CONTRACT_TRANSITION_AUTHORITY_INVALID")
        );

        // 3. Stale accepted_base_sha fails closed.
        let err = verify_signed_contract_transition_record(
            &keys,
            &valid,
            &stale_base,
            Some("coder-1"),
            150,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("CONTRACT_TRANSITION_BASE_MISMATCH"),
            "err={err}"
        );

        // 4. Untrusted signer fails closed.
        let untrusted = make_envelope(
            &stranger,
            "owner-alice",
            &base_sha,
            std::slice::from_ref(&entry),
            reason,
            100,
            200,
        );
        let err = verify_signed_contract_transition_record(
            &keys,
            &untrusted,
            &base_sha,
            Some("coder-1"),
            150,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("CONTRACT_TRANSITION_SIGNATURE_INVALID"),
            "err={err}"
        );

        // 5. Forbidden paths (package.json, .decapod/config.toml, workflows, traversal) fail closed.
        for forbidden in [
            "package.json",
            ".decapod/config.toml",
            ".github/workflows/ci.yml",
            "../escape.test.js",
        ] {
            let bad = make_envelope(
                &issuer,
                "owner-alice",
                &base_sha,
                &[RetiredVerifierEntry {
                    path: forbidden.into(),
                    candidate_sha256: format!("sha256:{}", "d".repeat(64)),
                }],
                reason,
                100,
                200,
            );
            let err = verify_signed_contract_transition_record(
                &keys,
                &bad,
                &base_sha,
                Some("coder-1"),
                150,
            )
            .unwrap_err();
            assert!(
                err.to_string()
                    .contains("CONTRACT_TRANSITION_FORBIDDEN_PATH"),
                "forbidden={forbidden} err={err}"
            );
        }

        // 6. Expired, not-yet-valid, and excessive-TTL envelopes fail closed.
        assert!(
            verify_signed_contract_transition_record(&keys, &valid, &base_sha, None, 99).is_err()
        );
        assert!(
            verify_signed_contract_transition_record(&keys, &valid, &base_sha, None, 200).is_err()
        );
        let too_long = make_envelope(
            &issuer,
            "owner-alice",
            &base_sha,
            std::slice::from_ref(&entry),
            reason,
            100,
            100 + MAX_APPROVAL_SECONDS + 1,
        );
        assert!(
            verify_signed_contract_transition_record(&keys, &too_long, &base_sha, None, 150)
                .is_err()
        );
    }

    #[test]
    fn signers_with_webauthn_keys_parses_alongside_ed25519_keys_2867() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let issuer = Ed25519KeyPair::from_seed_unchecked(&[7u8; 32]).unwrap();
        let pub_hex: String = issuer
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let signers_json = serde_json::to_vec(&serde_json::json!({
            "schema": SIGNERS_SCHEMA,
            "keys": { "owner-bob": pub_hex },
            "webauthn_keys": {
                "workstation-passkey": {
                    "credential_id": "cred_demo_123",
                    "rp_id": "localhost"
                }
            }
        }))
        .unwrap();
        let base_sha = "a".repeat(40);
        let entry = RetiredVerifierEntry {
            path: "tests/legacy.test.js".into(),
            candidate_sha256: format!("sha256:{}", "b".repeat(64)),
        };
        let tid = compute_contract_transition_id(
            &base_sha,
            std::slice::from_ref(&entry),
            "contract shift",
        )
        .unwrap();
        let msg = contract_transition_signing_message(
            "owner-bob",
            &tid,
            &base_sha,
            std::slice::from_ref(&entry),
            "contract shift",
            100,
            200,
        )
        .unwrap();
        let sig_hex: String = issuer
            .sign(&msg)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let env = serde_json::to_vec(&SignedContractTransitionApproval {
            schema: CONTRACT_TRANSITION_APPROVAL_SCHEMA.into(),
            key_id: "owner-bob".into(),
            transition_id: tid,
            accepted_base_sha: base_sha.clone(),
            retired_verifiers: vec![entry],
            reason: "contract shift".into(),
            issued_at: 100,
            expires_at: 200,
            signature: sig_hex,
        })
        .unwrap();

        let verified = verify_signed_contract_transition_record(
            &signers_json,
            &env,
            &base_sha,
            Some("coder-1"),
            150,
        )
        .expect("Signers file carrying webauthn_keys alongside keys must parse and verify");
        assert_eq!(verified.key_id, "owner-bob");
    }

    #[test]
    fn github_issue_comment_approval_verifies_maintainer_and_rejects_unprivileged_bots_and_revocations_2882()
     {
        let subject = ResolvedTransitionSubject {
            repo: "DecapodLabs/example".into(),
            base_sha: "a".repeat(40),
            head_sha: "b".repeat(40),
            tree_oid: "c".repeat(40),
            transition_id: "d".repeat(64),
        };
        let account = |id, login: &str, user_type: &str| GitHubReviewUser {
            id,
            login: login.into(),
            user_type: Some(user_type.into()),
        };
        let issue = GitHubIssuePayload {
            number: 2882,
            state: "open".into(),
            repository_url: Some("https://api.github.com/repos/DecapodLabs/example".into()),
            html_url: Some("https://github.com/DecapodLabs/example/issues/2882".into()),
            pull_request: None,
            user: Some(account(10, "owner-alice", "User")),
        };
        let now = crate::core::time::parse_rfc3339("2026-12-31T03:10:00Z")
            .unwrap()
            .unix_timestamp();
        let approve_comment = GitHubIssueCommentPayload {
            id: 5001,
            body: Some(format!(
                "Approved intentional contract transition {}",
                subject.transition_id
            )),
            user: Some(account(10, "owner-alice", "User")),
            created_at: Some("2026-12-31T03:00:00Z".into()),
            updated_at: Some("2026-12-31T03:00:00Z".into()),
        };

        // 1. Positive: solo repo owner who opened the issue approves with ADMIN permission
        //    for an agent requester.
        let receipt = verify_github_issue_comment_payload(
            &subject.repo,
            &subject,
            CONTRACT_TRANSITION_SCOPE,
            2882,
            &issue,
            std::slice::from_ref(&approve_comment),
            None,
            Some("agy-worker"),
            |_, _| Ok("admin".into()),
            now,
        )
        .expect("maintainer issue approval must succeed");
        assert_eq!(receipt.human_decision_maker, "github:owner-alice(ADMIN)");
        assert_eq!(receipt.authority_basis, "github_issue_comment");
        assert_eq!(receipt.github_issue_number, Some(2882));
        assert_eq!(receipt.github_comment_id, Some(5001));
        assert_eq!(receipt.github_pr_number, None);
        assert_eq!(receipt.github_review_id, None);
        assert_eq!(receipt.issued_at_epoch, now - 600);
        assert_eq!(receipt.expires_at_epoch, now + 3_000);

        // 2. Positive: live re-verification with exact expected_comment_id yields identical digest,
        //    and MAINTAIN / WRITE permissions are admitted.
        for perm in ["admin", "maintain", "write"] {
            let recheck = verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &issue,
                std::slice::from_ref(&approve_comment),
                Some(5001),
                Some("agy-worker"),
                |_, _| Ok(perm.into()),
                now + 30,
            )
            .expect("maintainer permission must verify");
            if perm == "admin" {
                assert_eq!(recheck.receipt_digest, receipt.receipt_digest);
            }
        }

        // 3. Negative: unprivileged commenters (read, triage, none) MUST be rejected.
        for low_perm in ["read", "triage", "none", ""] {
            let err = verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &issue,
                std::slice::from_ref(&approve_comment),
                None,
                Some("agy-worker"),
                |_, _| Ok(low_perm.into()),
                now,
            )
            .unwrap_err();
            assert!(
                err.to_string().contains("GITHUB_ISSUE_APPROVAL_NOT_FOUND"),
                "low perm '{low_perm}' must fail closed, got: {err}"
            );
        }

        // 4. Negative: permission API / network / auth error MUST fail closed.
        let net_err = verify_github_issue_comment_payload(
            &subject.repo,
            &subject,
            CONTRACT_TRANSITION_SCOPE,
            2882,
            &issue,
            std::slice::from_ref(&approve_comment),
            None,
            Some("agy-worker"),
            |_, _| {
                Err(DecapodError::ValidationError(
                    "GITHUB_PR_APPROVAL_API_ERROR: network unreachable".into(),
                ))
            },
            now,
        )
        .unwrap_err();
        assert!(net_err.to_string().contains("network unreachable"));

        // 5. Negative: wrong or missing transition_id, missing explicit approve/approved intent,
        //    negated approvals, bot accounts, agent handles, and self-approval MUST be rejected.
        for invalid_comment in [
            GitHubIssueCommentPayload {
                body: Some(format!("Approved {}", "e".repeat(64))),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                body: Some("Approved without transition id".into()),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                body: Some(format!(
                    "Please review transition {} before validation",
                    subject.transition_id
                )),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                body: Some(format!("LGTM {}", subject.transition_id)),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                body: Some(format!("Do not approve {}", subject.transition_id)),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                body: Some(format!("Not approved: {}", subject.transition_id)),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                user: Some(account(11, "release-bot", "Bot")),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                user: Some(account(12, "agent-helper", "User")),
                ..approve_comment.clone()
            },
            GitHubIssueCommentPayload {
                updated_at: Some("2026-12-31T01:00:00Z".into()),
                ..approve_comment.clone()
            },
        ] {
            assert!(
                verify_github_issue_comment_payload(
                    &subject.repo,
                    &subject,
                    CONTRACT_TRANSITION_SCOPE,
                    2882,
                    &issue,
                    &[invalid_comment],
                    None,
                    Some("agy-worker"),
                    |_, _| Ok("admin".into()),
                    now,
                )
                .is_err()
            );
        }

        // Self-approval: commenter login matches requesting_agent MUST fail closed.
        assert!(
            verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &issue,
                std::slice::from_ref(&approve_comment),
                None,
                Some("owner-alice"),
                |_, _| Ok("admin".into()),
                now,
            )
            .is_err()
        );

        // 6. Negative: later revocation/rejection comment supersedes earlier approval.
        let revoke_comment = GitHubIssueCommentPayload {
            id: 5002,
            body: Some(format!("Revoke {}", subject.transition_id)),
            user: Some(account(10, "owner-alice", "User")),
            created_at: Some("2026-12-31T03:05:00Z".into()),
            updated_at: Some("2026-12-31T03:05:00Z".into()),
        };
        assert!(
            verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &issue,
                &[approve_comment.clone(), revoke_comment],
                Some(5001),
                Some("agy-worker"),
                |_, _| Ok("admin".into()),
                now,
            )
            .is_err()
        );

        // 7. Negative: closed issue, PR-as-issue, wrong repo, and mismatched expected_comment_id fail closed.
        let closed_issue = GitHubIssuePayload {
            state: "closed".into(),
            ..issue.clone()
        };
        assert!(
            verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &closed_issue,
                std::slice::from_ref(&approve_comment),
                None,
                Some("agy-worker"),
                |_, _| Ok("admin".into()),
                now,
            )
            .is_err()
        );
        let pr_as_issue = GitHubIssuePayload {
            pull_request: Some(
                json!({"url": "https://api.github.com/repos/DecapodLabs/example/pulls/2882"}),
            ),
            ..issue.clone()
        };
        let pr_err = verify_github_issue_comment_payload(
            &subject.repo,
            &subject,
            CONTRACT_TRANSITION_SCOPE,
            2882,
            &pr_as_issue,
            std::slice::from_ref(&approve_comment),
            None,
            Some("agy-worker"),
            |_, _| Ok("admin".into()),
            now,
        )
        .unwrap_err();
        assert!(pr_err.to_string().contains("GITHUB_ISSUE_APPROVAL_IS_PR"));
        assert!(
            verify_github_issue_comment_payload(
                &subject.repo,
                &subject,
                CONTRACT_TRANSITION_SCOPE,
                2882,
                &issue,
                std::slice::from_ref(&approve_comment),
                Some(9999),
                Some("agy-worker"),
                |_, _| Ok("admin".into()),
                now,
            )
            .is_err()
        );
    }

    #[test]
    fn load_ed25519_pkcs8_keypair_accepts_48_byte_v1_and_rejects_corrupted_v2_2867() {
        let seed = [0x37u8; 32];
        let expected = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let mut pkcs8_v1 = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        pkcs8_v1.extend_from_slice(&seed);
        assert_eq!(pkcs8_v1.len(), 48);

        // Strict `from_pkcs8` rejects 48-byte PKCS#8 v1; our loader accepts it and derives the exact pubkey.
        assert!(Ed25519KeyPair::from_pkcs8(&pkcs8_v1).is_err());
        let loaded_v1 = load_ed25519_pkcs8_keypair(&pkcs8_v1)
            .expect("48-byte PKCS#8 v1 Ed25519 DER must be accepted");
        assert_eq!(
            loaded_v1.public_key().as_ref(),
            expected.public_key().as_ref()
        );

        // Standard 83-byte PKCS#8 v2 succeeds cleanly.
        let rng = ring::rand::SystemRandom::new();
        let v2_doc = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let loaded_v2 = load_ed25519_pkcs8_keypair(v2_doc.as_ref())
            .expect("83-byte PKCS#8 v2 Ed25519 DER must be accepted");
        assert_eq!(loaded_v2.public_key().as_ref().len(), 32);

        // Negative control: corrupted PKCS#8 v2 (mismatched embedded pubkey) MUST STILL be rejected!
        let mut corrupted_v2 = v2_doc.as_ref().to_vec();
        let last = corrupted_v2.len() - 1;
        corrupted_v2[last] ^= 0x01;
        assert!(load_ed25519_pkcs8_keypair(&corrupted_v2).is_err());
    }
}
