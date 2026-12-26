//! Zero-setup authorized contributor Cloud onboarding, cross-clone trusted
//! custody reuse, minimal GitHub sign-in handoff, and automatic action
//! resumption without local SQLite fallback (#1896).
//!
//! Model: an administrator configures `[repo].backend = "cloud"` once in
//! `.decapod/config.toml` and authorizes contributor GitHub handles per
//! repository. Any authorized contributor clones the repo and prompts their
//! agent directly — no `init`, no config edit, no org/project picker, no
//! invitation-link redemption, and no admin console visit.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION: &str =
    "decapod.cloud-zero-setup-onboarding.v1";

/// Discovered repository backend configuration from committed `.decapod/config.toml`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommittedRepoBackend {
    Local,
    Cloud,
}

/// Trusted identity custody state present on the contributor's machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContributorCustodyState {
    TrustedSessionReusable {
        github_handle: String,
        account_id: String,
        dpop_thumbprint: String,
        expires_at_epoch: u64,
    },
    UnauthenticatedFreshClone,
    ExpiredOrRevoked {
        github_handle: String,
        reason: String,
    },
}

/// Server-authoritative repository grant and seat capacity snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServerRepositoryGrant {
    pub repo_slug: String,
    pub immutable_project_id: String,
    pub organization_id: String,
    pub authorized_github_handles: BTreeSet<String>,
    pub revoked_github_handles: BTreeSet<String>,
    pub purchased_seat_capacity: u32,
    pub active_seats_used: u32,
}

/// Original contributor prompt/action preserved across a minimal GitHub sign-in
/// handoff so the agent resumes automatically without reconstructing intent (#1896).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingContributorAction {
    pub operation_id: String,
    pub clone_root: PathBuf,
    pub original_prompt_digest: String,
}

/// Typed onboarding blocker codes (always fail-closed with zero SQLite fallback).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingBlockerCode {
    RepositorySlugUndiscoverable,
    RepositoryScopeMismatch,
    ContributorUnauthorizedForRepository,
    ContributorRevoked,
    PurchasedSeatCapacityExhausted,
    SessionExpiredOrRevoked,
    PendingOperationMismatch,
}

/// Outcome of zero-setup contributor onboarding discovery and activation (#1896).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloudOnboardingDisposition {
    LocalBackendNoCloudEgress,
    ReadyToExecute,
    MinimalGitHubSignInRequired,
    Blocked,
}

/// Request evaluated when an agent begins ordinary work inside a fresh clone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ZeroSetupOnboardingRequest {
    pub committed_backend: CommittedRepoBackend,
    pub discovered_origin_url: String,
    pub now_epoch: u64,
    pub custody: ContributorCustodyState,
    pub server_grant: Option<ServerRepositoryGrant>,
    pub pending_action: PendingContributorAction,
}

/// Deterministic zero-setup contributor onboarding receipt (#1896).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ZeroSetupOnboardingVerdict {
    pub schema_version: String,
    pub binary_version: String,
    pub disposition: CloudOnboardingDisposition,
    pub discovered_repo_slug: Option<String>,
    pub immutable_project_id: Option<String>,
    pub authenticated_github_handle: Option<String>,
    pub reused_existing_trusted_custody: bool,
    pub human_handoff_required: bool,
    pub minimal_signin_url: Option<String>,
    pub resumed_operation_id: Option<String>,
    pub preserved_prompt_digest: String,
    pub contributor_setup_commands_required: bool,
    pub local_sqlite_created: bool,
    pub network_egress_performed: bool,
    pub blockers: Vec<OnboardingBlockerCode>,
    pub receipt_digest: String,
}

/// Normalize a Git HTTPS or SSH remote URL into a canonical lowercase `owner/repo` slug.
#[must_use]
pub fn normalize_github_repo_slug(origin_url: &str) -> Option<String> {
    let trimmed = origin_url.trim().trim_end_matches('/');
    let path_part = trimmed
        .strip_prefix("git@github.com:")
        .or_else(|| trimmed.strip_prefix("https://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))?;
    let clean = path_part.strip_suffix(".git").unwrap_or(path_part);
    let mut parts = clean.split('/');
    let owner = parts.next()?.trim();
    let repo = parts.next()?.trim();
    if owner.is_empty() || repo.is_empty() || parts.next().is_some() {
        return None;
    }
    Some(format!(
        "{}/{}",
        owner.to_ascii_lowercase(),
        repo.to_ascii_lowercase()
    ))
}

/// Inspect a repository's committed `.decapod/config.toml` to determine whether
/// `[repo].backend = "cloud"` was configured by the repository administrator.
#[must_use]
pub fn discover_committed_repo_backend(repo_root: &Path) -> CommittedRepoBackend {
    let cfg_path = repo_root.join(".decapod/config.toml");
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return CommittedRepoBackend::Local;
    };
    let Ok(val) = toml::from_str::<toml::Value>(&raw) else {
        return CommittedRepoBackend::Local;
    };
    let is_cloud = val
        .get("repo")
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("backend"))
        .and_then(toml::Value::as_str)
        .is_some_and(|b| b.eq_ignore_ascii_case("cloud"));
    if is_cloud {
        CommittedRepoBackend::Cloud
    } else {
        CommittedRepoBackend::Local
    }
}

fn minimal_darkmatter_signin_url(repo_slug: &str, operation_id: &str) -> String {
    let base = crate::core::cloud_client::pricing_enrollment_url(Some(repo_slug));
    let encoded_op = crate::core::cloud_client::encode_rfc3986(operation_id);
    format!("{base}&op={encoded_op}")
}

fn compute_receipt_digest(
    disposition: CloudOnboardingDisposition,
    slug: Option<&str>,
    project_id: Option<&str>,
    handle: Option<&str>,
    op_id: &str,
    prompt_digest: &str,
    blockers: &[OnboardingBlockerCode],
) -> String {
    let payload = serde_json::json!({
        "schema_version": CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION,
        "disposition": disposition,
        "repo_slug": slug,
        "immutable_project_id": project_id,
        "github_handle": handle,
        "operation_id": op_id,
        "prompt_digest": prompt_digest,
        "blockers": blockers,
    });
    format!("{:x}", Sha256::digest(payload.to_string().as_bytes()))
}

/// Evaluate zero-setup Cloud contributor onboarding inside a fresh clone (#1896).
///
/// - Local-backend repos short-circuit with `LocalBackendNoCloudEgress` and zero
///   network egress.
/// - Cloud-backend repos discover `owner/repo` from the clone's origin URL,
///   reuse valid cross-clone trusted custody for already-registered authorized
///   contributors with zero human handoff, or emit a minimal GitHub sign-in
///   handoff preserving exact `operation_id` and `original_prompt_digest` for
///   never-registered / unauthenticated contributors.
/// - Unauthorized handles, revoked handles, scope mismatches, and exhausted seat
///   capacity all fail closed with `local_sqlite_created = false`.
#[must_use]
pub fn evaluate_zero_setup_onboarding(
    request: &ZeroSetupOnboardingRequest,
) -> ZeroSetupOnboardingVerdict {
    if request.committed_backend == CommittedRepoBackend::Local {
        let receipt_digest = compute_receipt_digest(
            CloudOnboardingDisposition::LocalBackendNoCloudEgress,
            None,
            None,
            None,
            &request.pending_action.operation_id,
            &request.pending_action.original_prompt_digest,
            &[],
        );
        return ZeroSetupOnboardingVerdict {
            schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
            binary_version: env!("CARGO_PKG_VERSION").to_owned(),
            disposition: CloudOnboardingDisposition::LocalBackendNoCloudEgress,
            discovered_repo_slug: None,
            immutable_project_id: None,
            authenticated_github_handle: None,
            reused_existing_trusted_custody: false,
            human_handoff_required: false,
            minimal_signin_url: None,
            resumed_operation_id: Some(request.pending_action.operation_id.clone()),
            preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
            contributor_setup_commands_required: false,
            local_sqlite_created: false,
            network_egress_performed: false,
            blockers: vec![],
            receipt_digest,
        };
    }

    let Some(discovered_slug) = normalize_github_repo_slug(&request.discovered_origin_url) else {
        let blockers = vec![OnboardingBlockerCode::RepositorySlugUndiscoverable];
        let receipt_digest = compute_receipt_digest(
            CloudOnboardingDisposition::Blocked,
            None,
            None,
            None,
            &request.pending_action.operation_id,
            &request.pending_action.original_prompt_digest,
            &blockers,
        );
        return ZeroSetupOnboardingVerdict {
            schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
            binary_version: env!("CARGO_PKG_VERSION").to_owned(),
            disposition: CloudOnboardingDisposition::Blocked,
            discovered_repo_slug: None,
            immutable_project_id: None,
            authenticated_github_handle: None,
            reused_existing_trusted_custody: false,
            human_handoff_required: false,
            minimal_signin_url: None,
            resumed_operation_id: None,
            preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
            contributor_setup_commands_required: false,
            local_sqlite_created: false,
            network_egress_performed: false,
            blockers,
            receipt_digest,
        };
    };

    match &request.custody {
        ContributorCustodyState::UnauthenticatedFreshClone
        | ContributorCustodyState::ExpiredOrRevoked { .. } => {
            let blockers = if matches!(
                request.custody,
                ContributorCustodyState::ExpiredOrRevoked { .. }
            ) {
                vec![OnboardingBlockerCode::SessionExpiredOrRevoked]
            } else {
                vec![]
            };
            let signin_url = minimal_darkmatter_signin_url(
                &discovered_slug,
                &request.pending_action.operation_id,
            );
            let receipt_digest = compute_receipt_digest(
                CloudOnboardingDisposition::MinimalGitHubSignInRequired,
                Some(&discovered_slug),
                None,
                None,
                &request.pending_action.operation_id,
                &request.pending_action.original_prompt_digest,
                &blockers,
            );
            ZeroSetupOnboardingVerdict {
                schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
                binary_version: env!("CARGO_PKG_VERSION").to_owned(),
                disposition: CloudOnboardingDisposition::MinimalGitHubSignInRequired,
                discovered_repo_slug: Some(discovered_slug),
                immutable_project_id: None,
                authenticated_github_handle: None,
                reused_existing_trusted_custody: false,
                human_handoff_required: true,
                minimal_signin_url: Some(signin_url),
                resumed_operation_id: Some(request.pending_action.operation_id.clone()),
                preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
                contributor_setup_commands_required: false,
                local_sqlite_created: false,
                network_egress_performed: true,
                blockers,
                receipt_digest,
            }
        }
        ContributorCustodyState::TrustedSessionReusable {
            github_handle,
            expires_at_epoch,
            ..
        } => {
            if *expires_at_epoch <= request.now_epoch {
                let blockers = vec![OnboardingBlockerCode::SessionExpiredOrRevoked];
                let signin_url = minimal_darkmatter_signin_url(
                    &discovered_slug,
                    &request.pending_action.operation_id,
                );
                let receipt_digest = compute_receipt_digest(
                    CloudOnboardingDisposition::MinimalGitHubSignInRequired,
                    Some(&discovered_slug),
                    None,
                    Some(github_handle),
                    &request.pending_action.operation_id,
                    &request.pending_action.original_prompt_digest,
                    &blockers,
                );
                return ZeroSetupOnboardingVerdict {
                    schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
                    binary_version: env!("CARGO_PKG_VERSION").to_owned(),
                    disposition: CloudOnboardingDisposition::MinimalGitHubSignInRequired,
                    discovered_repo_slug: Some(discovered_slug),
                    immutable_project_id: None,
                    authenticated_github_handle: Some(github_handle.clone()),
                    reused_existing_trusted_custody: false,
                    human_handoff_required: true,
                    minimal_signin_url: Some(signin_url),
                    resumed_operation_id: Some(request.pending_action.operation_id.clone()),
                    preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
                    contributor_setup_commands_required: false,
                    local_sqlite_created: false,
                    network_egress_performed: true,
                    blockers,
                    receipt_digest,
                };
            }

            let Some(grant) = &request.server_grant else {
                let blockers = vec![OnboardingBlockerCode::ContributorUnauthorizedForRepository];
                let receipt_digest = compute_receipt_digest(
                    CloudOnboardingDisposition::Blocked,
                    Some(&discovered_slug),
                    None,
                    Some(github_handle),
                    &request.pending_action.operation_id,
                    &request.pending_action.original_prompt_digest,
                    &blockers,
                );
                return ZeroSetupOnboardingVerdict {
                    schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
                    binary_version: env!("CARGO_PKG_VERSION").to_owned(),
                    disposition: CloudOnboardingDisposition::Blocked,
                    discovered_repo_slug: Some(discovered_slug),
                    immutable_project_id: None,
                    authenticated_github_handle: Some(github_handle.clone()),
                    reused_existing_trusted_custody: false,
                    human_handoff_required: false,
                    minimal_signin_url: None,
                    resumed_operation_id: None,
                    preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
                    contributor_setup_commands_required: false,
                    local_sqlite_created: false,
                    network_egress_performed: true,
                    blockers,
                    receipt_digest,
                };
            };

            let normalized_handle = github_handle.trim().to_ascii_lowercase();
            let mut blockers = BTreeSet::new();
            if grant.repo_slug.to_ascii_lowercase() != discovered_slug {
                blockers.insert(OnboardingBlockerCode::RepositoryScopeMismatch);
            }
            if grant
                .revoked_github_handles
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&normalized_handle))
            {
                blockers.insert(OnboardingBlockerCode::ContributorRevoked);
            }
            let is_authorized = grant
                .authorized_github_handles
                .iter()
                .any(|h| h.eq_ignore_ascii_case(&normalized_handle));
            if !is_authorized {
                blockers.insert(OnboardingBlockerCode::ContributorUnauthorizedForRepository);
            }
            if grant.active_seats_used > grant.purchased_seat_capacity {
                blockers.insert(OnboardingBlockerCode::PurchasedSeatCapacityExhausted);
            }

            let blockers_vec: Vec<OnboardingBlockerCode> = blockers.into_iter().collect();
            let ready = blockers_vec.is_empty();
            let disposition = if ready {
                CloudOnboardingDisposition::ReadyToExecute
            } else {
                CloudOnboardingDisposition::Blocked
            };
            let project_id = if ready {
                Some(grant.immutable_project_id.clone())
            } else {
                None
            };
            let receipt_digest = compute_receipt_digest(
                disposition,
                Some(&discovered_slug),
                project_id.as_deref(),
                Some(&normalized_handle),
                &request.pending_action.operation_id,
                &request.pending_action.original_prompt_digest,
                &blockers_vec,
            );
            ZeroSetupOnboardingVerdict {
                schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
                binary_version: env!("CARGO_PKG_VERSION").to_owned(),
                disposition,
                discovered_repo_slug: Some(discovered_slug),
                immutable_project_id: project_id,
                authenticated_github_handle: Some(normalized_handle),
                reused_existing_trusted_custody: ready,
                human_handoff_required: false,
                minimal_signin_url: None,
                resumed_operation_id: if ready {
                    Some(request.pending_action.operation_id.clone())
                } else {
                    None
                },
                preserved_prompt_digest: request.pending_action.original_prompt_digest.clone(),
                contributor_setup_commands_required: false,
                local_sqlite_created: false,
                network_egress_performed: true,
                blockers: blockers_vec,
                receipt_digest,
            }
        }
    }
}

/// Resume a previously paused contributor action immediately after the minimal
/// GitHub sign-in completes, verifying exact `operation_id` parity so the agent
/// never reconstructs or drops the original request (#1896).
#[must_use]
pub fn resume_after_minimal_github_signin(
    prior_handoff: &ZeroSetupOnboardingVerdict,
    resumed_request: &ZeroSetupOnboardingRequest,
) -> ZeroSetupOnboardingVerdict {
    if prior_handoff.resumed_operation_id.as_deref()
        != Some(resumed_request.pending_action.operation_id.as_str())
        || prior_handoff.preserved_prompt_digest
            != resumed_request.pending_action.original_prompt_digest
    {
        let blockers = vec![OnboardingBlockerCode::PendingOperationMismatch];
        let receipt_digest = compute_receipt_digest(
            CloudOnboardingDisposition::Blocked,
            prior_handoff.discovered_repo_slug.as_deref(),
            None,
            None,
            &resumed_request.pending_action.operation_id,
            &resumed_request.pending_action.original_prompt_digest,
            &blockers,
        );
        return ZeroSetupOnboardingVerdict {
            schema_version: CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION.to_owned(),
            binary_version: env!("CARGO_PKG_VERSION").to_owned(),
            disposition: CloudOnboardingDisposition::Blocked,
            discovered_repo_slug: prior_handoff.discovered_repo_slug.clone(),
            immutable_project_id: None,
            authenticated_github_handle: None,
            reused_existing_trusted_custody: false,
            human_handoff_required: false,
            minimal_signin_url: None,
            resumed_operation_id: None,
            preserved_prompt_digest: resumed_request
                .pending_action
                .original_prompt_digest
                .clone(),
            contributor_setup_commands_required: false,
            local_sqlite_created: false,
            network_egress_performed: false,
            blockers,
            receipt_digest,
        };
    }

    let mut verdict = evaluate_zero_setup_onboarding(resumed_request);
    // Freshly authenticated post-signin activation is not a reused pre-existing session.
    verdict.reused_existing_trusted_custody = false;
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_signin_urls_use_canonical_darkmatter_pro_funnel_without_dead_auth_route() {
        let pending = PendingContributorAction {
            operation_id: "op_funnel_001".to_owned(),
            clone_root: PathBuf::from("/tmp/clone-funnel"),
            original_prompt_digest: "sha256:prompt-funnel".to_owned(),
        };

        let fresh = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
            committed_backend: CommittedRepoBackend::Cloud,
            discovered_origin_url: "git@github.com:DecapodLabs/decapod.git".to_owned(),
            now_epoch: 1_797_500_000,
            custody: ContributorCustodyState::UnauthenticatedFreshClone,
            server_grant: None,
            pending_action: pending.clone(),
        });
        assert_eq!(
            fresh.disposition,
            CloudOnboardingDisposition::MinimalGitHubSignInRequired
        );
        let fresh_url = fresh
            .minimal_signin_url
            .as_deref()
            .expect("fresh clone sign-in URL");
        assert_eq!(
            fresh_url,
            "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=decapodlabs%2Fdecapod&op=op_funnel_001"
        );
        assert!(!fresh_url.contains("/auth/github"));
        assert_eq!(fresh_url.matches('?').count(), 1);

        let expired = evaluate_zero_setup_onboarding(&ZeroSetupOnboardingRequest {
            committed_backend: CommittedRepoBackend::Cloud,
            discovered_origin_url: "https://github.com/DecapodLabs/decapod.git".to_owned(),
            now_epoch: 1_797_600_000,
            custody: ContributorCustodyState::TrustedSessionReusable {
                github_handle: "alice".to_owned(),
                account_id: "acct_alice".to_owned(),
                dpop_thumbprint: "jkt_alice".to_owned(),
                expires_at_epoch: 1_797_500_000,
            },
            server_grant: None,
            pending_action: PendingContributorAction {
                operation_id: "op/with spaces&q=1".to_owned(),
                ..pending
            },
        });
        assert_eq!(
            expired.disposition,
            CloudOnboardingDisposition::MinimalGitHubSignInRequired
        );
        let expired_url = expired
            .minimal_signin_url
            .as_deref()
            .expect("expired session sign-in URL");
        assert_eq!(
            expired_url,
            "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=decapodlabs%2Fdecapod&op=op%2Fwith%20spaces%26q%3D1"
        );
        assert!(!expired_url.contains("/auth/github"));
        assert_eq!(expired_url.matches('?').count(), 1);
    }
}
