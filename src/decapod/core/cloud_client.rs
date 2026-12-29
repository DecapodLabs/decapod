//! Repository-bound cloud session orchestration. Dactyl owns every network hop;
//! this module owns private custody and decides which operations may be retried.

use crate::core::backend::StorageContext;
#[cfg(feature = "supabase-cloud")]
use crate::core::backend::{BackendRoute, CloudDatastore};
#[cfg(feature = "supabase-cloud")]
use crate::core::cloud_session::{Bootstrap, Phase, Session, SessionGuard};
use crate::core::cloud_session::{SessionState, SessionStore};
use crate::core::error::{
    CloudAuthDiagnostic, CloudAuthErrorCode, CloudAuthStatus, CloudFailureClass, DecapodError,
};
use crate::core::repo_identity::RepositoryIdentity;
use std::path::Path;
use std::time::Duration;

const LOCK_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(feature = "supabase-cloud")]
const REFRESH_LEAD_SECONDS: i64 = 60;
const RESTART: &str = "Agent: preserve the interrupted task and operation ID, then run `decapod cloud login --restart` to start a fresh sign-in without replaying the interrupted exchange. Share its browser link with the user, resume the saved flow, and retry the original task. The user does not need another CLI command.";
/// Canonical customer-facing Darkmatter destination for Cloud enrollment,
/// account management, and billing. Decapod Local remains account-free.
pub const CLOUD_DARKMATTER_URL: &str = "https://decapodlabs.ai/darkmatter/";
/// Canonical Darkmatter Pro purchase-first browser destination for CLI Cloud enrollment and billing.
pub const CLOUD_PRICING_URL: &str =
    "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli";
/// Canonical Darkmatter Pro purchase-first browser destination for CLI Cloud enrollment and sign-up.
pub const CLOUD_SIGNUP_URL: &str = CLOUD_PRICING_URL;

fn valid_repo_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment.len() <= 200
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub(crate) fn encode_rfc3986(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

pub(crate) fn is_valid_repo_slug(slug: &str) -> bool {
    let Some((owner, repo)) = slug.split_once('/') else {
        return false;
    };
    valid_repo_segment(owner) && valid_repo_segment(repo)
}

fn valid_destination_step(step: &str) -> bool {
    !step.is_empty()
        && step.len() <= 32
        && step
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

/// Build the canonical customer-facing Darkmatter browser destination URL,
/// preserving an optional validated `step` and RFC 3986 encoded `<owner>/<repo>`
/// slug without guessing query separators or admitting arbitrary destinations.
pub fn darkmatter_destination_url(repo_slug: Option<&str>, step: Option<&str>) -> String {
    let mut params: Vec<String> = Vec::with_capacity(2);
    if let Some(valid_step) = step.filter(|s| valid_destination_step(s)) {
        params.push(format!("step={}", encode_rfc3986(valid_step)));
    }
    if let Some(slug) = repo_slug.filter(|s| is_valid_repo_slug(s)) {
        params.push(format!("repo={}", encode_rfc3986(slug)));
    }
    if params.is_empty() {
        CLOUD_DARKMATTER_URL.to_string()
    } else {
        format!("{CLOUD_DARKMATTER_URL}?{}", params.join("&"))
    }
}

/// Build the repository-scoped Darkmatter Pro purchase-first enrollment URL when `repo_slug` is
/// a valid `<owner>/<repo>` slug; otherwise fall back to [`CLOUD_PRICING_URL`].
pub fn pricing_enrollment_url(repo_slug: Option<&str>) -> String {
    if let Some(slug) = repo_slug.filter(|s| is_valid_repo_slug(s)) {
        format!("{CLOUD_PRICING_URL}&repo={}", encode_rfc3986(slug))
    } else {
        CLOUD_PRICING_URL.to_string()
    }
}

/// Build the repository-scoped Darkmatter Pro browser signup enrollment URL when `repo_slug` is
/// a valid `<owner>/<repo>` slug; otherwise fall back to [`CLOUD_SIGNUP_URL`].
pub fn signup_enrollment_url(repo_slug: Option<&str>) -> String {
    pricing_enrollment_url(repo_slug)
}

fn diagnostic(
    status: CloudAuthStatus,
    message: &str,
    next_action: impl Into<String>,
) -> DecapodError {
    DecapodError::CloudAuth(CloudAuthDiagnostic::new(status, message, next_action))
}

/// Bounded read-only retry budget for Cloud transport requests (`dactyl-db 0.26.0`).
///
/// Only provably read-only operations retry under this policy; mutating and
/// non-idempotent operations never replay automatically.
pub fn cloud_read_retry_budget() -> memoria_core::data_handler::ResourceBudget {
    memoria_core::data_handler::ResourceBudget::v1()
        .with_read_retry_policy(memoria_core::data_handler::ReadRetryPolicy::bounded())
}

#[cfg(feature = "supabase-cloud")]
fn attach_read_retry_budget(
    connector: memoria_core::data_handler::CloudConnector,
) -> memoria_core::data_handler::CloudConnector {
    connector
        .with_http_budget(cloud_read_retry_budget())
        .expect("bounded read retry policy is valid")
}

#[cfg(feature = "supabase-cloud")]
fn restart_required() -> DecapodError {
    DecapodError::CloudAuth(
        CloudAuthDiagnostic::new(
            CloudAuthStatus::RestartRequired,
            "A prior sign-in or refresh has an uncertain outcome. Its one-time request was not repeated.",
            RESTART,
        )
        .with_failure_class(CloudFailureClass::UnknownMutationOutcome)
        .with_readback_required(true),
    )
}

/// Staged first-party Darkmatter custom HTTPS origin (`dactyl-db 0.19.0` `#138`).
/// Default traffic remains on `DEFAULT_CLOUD_ORIGIN` until custom-domain cutover
/// is explicitly opted into via `DECAPOD_CLOUD_FIRST_PARTY_ORIGIN=1`.
#[cfg(feature = "supabase-cloud")]
pub const FIRST_PARTY_CLOUD_ORIGIN: &str = memoria_core::data_handler::FIRST_PARTY_CLOUD_ORIGIN;
#[cfg(not(feature = "supabase-cloud"))]
pub const FIRST_PARTY_CLOUD_ORIGIN: &str = "https://api.decapodlabs.ai";

#[cfg(feature = "supabase-cloud")]
pub const FIRST_PARTY_AUTH_PATH: &str = memoria_core::data_handler::FIRST_PARTY_AUTH_PATH;
#[cfg(not(feature = "supabase-cloud"))]
pub const FIRST_PARTY_AUTH_PATH: &str = "/auth";

#[cfg(feature = "supabase-cloud")]
pub const FIRST_PARTY_REPO_PATH_PREFIX: &str =
    memoria_core::data_handler::FIRST_PARTY_REPO_PATH_PREFIX;
#[cfg(not(feature = "supabase-cloud"))]
pub const FIRST_PARTY_REPO_PATH_PREFIX: &str = "/decapod";

/// Whether staged first-party custom HTTPS origin opt-in (`#138`) is active.
pub fn first_party_origin_opted_in() -> bool {
    std::env::var("DECAPOD_CLOUD_FIRST_PARTY_ORIGIN")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Build the canonical `/auth` application URL bound strictly to `connector`'s
/// verified origin (`dactyl-db 0.19.0` `#138`).
#[cfg(feature = "supabase-cloud")]
pub fn canonical_auth_url(
    connector: &memoria_core::data_handler::CloudConnector,
) -> Result<String, DecapodError> {
    connector.canonical_auth_url().map_err(transport_error)
}

/// Build the canonical `/decapod/<org>/<repo>` application URL bound strictly
/// to `connector`'s verified origin (`dactyl-db 0.19.0` `#138`).
#[cfg(feature = "supabase-cloud")]
pub fn canonical_repository_url(
    connector: &memoria_core::data_handler::CloudConnector,
    identity: &RepositoryIdentity,
) -> Result<String, DecapodError> {
    let Some((org, repo)) = identity.canonical_name.split_once('/') else {
        return Err(DecapodError::ValidationError(
            "Repository identity must be in canonical `<org>/<repo>` form.".into(),
        ));
    };
    connector
        .canonical_repository_url(org, repo)
        .map_err(|err| transport_error_for_repository(err, Some(&identity.canonical_name)))
}

/// Select only a logical cloud connection. The built-in deployment and its
/// physical transport belong to Dactyl. A loopback-only fixture override is
/// explicit, process-scoped and never persisted as project policy.
#[cfg(feature = "supabase-cloud")]
pub fn selected_origin() -> Result<String, DecapodError> {
    if let Some(origin) = std::env::var_os("DECAPOD_CLOUD_TEST_ORIGIN") {
        if std::env::var("DECAPOD_TEST_MODE").as_deref() != Ok("1") {
            return Err(DecapodError::Config(
                "The cloud fixture origin requires explicit test mode".into(),
            ));
        }
        let origin = origin
            .into_string()
            .map_err(|_| DecapodError::Config("Invalid cloud fixture origin".into()))?;
        // Dactyl owns URL parsing and transport policy. Restrict this CLI-only
        // fixture seam before any credential can be loaded or transmitted.
        memoria_core::data_handler::CloudConnector::validate_origin(&origin)?;
        if !(origin.starts_with("http://127.0.0.1:") || origin.starts_with("http://[::1]:")) {
            return Err(DecapodError::Config(
                "The cloud fixture origin must use a literal loopback address".into(),
            ));
        }
        return Ok(origin.trim_end_matches('/').to_owned());
    }
    if first_party_origin_opted_in() {
        return Ok(FIRST_PARTY_CLOUD_ORIGIN.to_owned());
    }
    Ok(memoria_core::data_handler::CloudConnector::default_origin())
}

#[cfg(not(feature = "supabase-cloud"))]
pub fn selected_origin() -> Result<String, DecapodError> {
    Err(DecapodError::Config(
        "Cloud requires the supabase-cloud capability; no local fallback is permitted".into(),
    ))
}

pub(crate) fn diagnostic_for_status_code(
    code: &str,
    repo_slug: Option<&str>,
) -> Option<CloudAuthDiagnostic> {
    let enroll_url = pricing_enrollment_url(repo_slug);
    let diagnostic = match code {
        "mfa_step_up_required" => {
            let mfa_url = crate::core::cloud_mfa::mfa_handoff_url(repo_slug);
            CloudAuthDiagnostic::new(
                CloudAuthStatus::MfaRequired,
                "Account-level AAL2 MFA step-up is required before device enrollment or privileged custody.",
                format!(
                    "Complete authenticator setup or MFA verification in the browser at {mfa_url} (setup keys stay strictly in the browser UI; never share keys, QR payloads, codes, or tokens in terminal or agent messages), then run `decapod cloud login --format json` and resume your original command."
                ),
            )
            .with_authorization_url(mfa_url)
            .with_error_code(CloudAuthErrorCode::MfaStepUpRequired)
        }
        "admin_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Unauthorized,
            "Organization administrator privileges are required for this operation.",
            "Ask an organization administrator to perform this action, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::AdminRequired),
        "owner_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Unauthorized,
            "Organization owner privileges are required to transfer ownership or modify owner custody.",
            "Ask the current organization owner to perform this action, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::OwnerRequired),
        "provider_quarantined" | "quarantined_provider_link" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "This OAuth provider identity link is currently quarantined and requires explicit confirmation or revocation.",
            "Run `decapod cloud identity resolve-quarantine --provider <google|github|gitlab> --decision <confirm|revoke>` before continuing.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::ProviderQuarantined),
        ),
        "custody_conflict" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "Darkmatter organization or member custody changed concurrently.",
            "Refresh live organization/member state (`decapod cloud orgs`, `decapod cloud members list`) and retry with the current revision.",
        )
        .with_error_code(CloudAuthErrorCode::CustodyConflict),
        "owner_protected" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Unauthorized,
            "Organization owner membership or seat is protected until ownership is explicitly transferred.",
            "Use `decapod cloud members transfer-ownership` before revoking the current owner.",
        )
        .with_error_code(CloudAuthErrorCode::OwnerProtected),
        "member_not_found" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The target member or seat slot was not found in this organization.",
            "Run `decapod cloud members list` to inspect current slot and member UUIDs.",
        )
        .with_error_code(CloudAuthErrorCode::MemberNotFound),
        "invitation_expired" | "invitation_not_found" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Expired,
            "The workspace invitation was not found, has already been consumed, or has expired.",
            "Run `decapod cloud invites list` to check pending invitations or request a new invite.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::InvitationNotFound),
        ),
        "project_not_found" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The target cloud repository project was not found or is not accessible to this organization.",
            "Run `decapod cloud projects` to verify the exact project identifier.",
        )
        .with_error_code(CloudAuthErrorCode::ProjectNotFound),
        "seat_revoked" => CloudAuthDiagnostic::new(
            CloudAuthStatus::EntitlementDenied,
            "This paid repository seat was revoked.",
            "Ask an organization administrator to assign an active slot via `decapod cloud members assign`.",
        )
        .with_error_code(CloudAuthErrorCode::SeatRevoked),
        "billing_not_configured" | "billing_unavailable" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "Darkmatter billing or portal configuration is unavailable for this organization.",
            "Check organization subscription enrollment or retry once billing integration is configured.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::BillingUnavailable),
        ),
        "invalid_request" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The cloud service rejected the request parameters (`invalid_request`).",
            "Verify the command parameters and organization/project identifiers, then retry without resetting sign-in.",
        )
        .with_error_code(CloudAuthErrorCode::InvalidRequest),
        "registration_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RegistrationRequired,
            "The service has not registered this account.",
            "Complete account registration in Darkmatter Settings, then retry.",
        ),
        "provider_link_stepup_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderLinkStepupRequired,
            "The service requires provider-link verification for this account.",
            "Complete provider verification in Darkmatter Settings, then retry.",
        ),
        "code_host_link_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The managed account needs a verified code-host link.",
            "Complete account linking in the cloud portal, then retry.",
        ),
        "signup_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::PaymentRequired,
            "Complete Darkmatter signup and subscription enrollment to unlock this repository.",
            format!(
                "Open {enroll_url} to complete enrollment for this repository, then retry your command."
            ),
        )
        .with_enrollment_url(enroll_url)
        .with_error_code(CloudAuthErrorCode::SignupRequired),
        "payment_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::PaymentRequired,
            "This repository requires an active Darkmatter subscription before governed access can resume.",
            format!(
                "Open {enroll_url} to subscribe and enroll this repository (no Admin setup wizard is required), then retry your original command once checkout completes."
            ),
        )
        .with_enrollment_url(enroll_url),
        "pending_fulfillment" | "payment_pending" | "order_pending" => {
            let mut diag = CloudAuthDiagnostic::new(
                CloudAuthStatus::PendingFulfillment,
                "Payment is complete and Darkmatter is finalizing repository fulfillment.",
                "Keep the saved session (do not restart sign-in), wait briefly for webhook fulfillment to settle, and retry `decapod cloud login --format json` or your original command.",
            );
            if code == "payment_pending" {
                diag = diag.with_error_code(CloudAuthErrorCode::PaymentPending);
            }
            diag
        }
        "admin_approval_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::AdminApprovalRequired,
            "This account does not have an assigned paid repository seat; organization admin privileges alone do not grant repository data access.",
            "Organization admin access and paid repository seats are separate. Contact your organization administrator to request access to this repository.",
        )
        .with_error_code(CloudAuthErrorCode::AdminApprovalRequired),
        "repository_capacity_exhausted" => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "All purchased contributor seats for this repository are currently assigned.",
            "Contact your organization administrator to request access to this repository.",
        )
        .with_error_code(CloudAuthErrorCode::RepositoryCapacityExhausted),
        "repository_reservation_exhausted" => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "No unbound Darkmatter repository reservation slots remain for this organization.",
            format!(
                "Purchase an additional repository slot at {enroll_url}, or ask an organization administrator to bind or release a reservation slot."
            ),
        )
        .with_enrollment_url(enroll_url)
        .with_error_code(CloudAuthErrorCode::RepositoryReservationExhausted),
        "reservation_available_for_binding" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "A purchased Darkmatter repository reservation is ready to bind to this repository.",
            "Open Darkmatter Settings -> Repositories to bind an available reservation slot to this repository, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::ReservationAvailableForBinding),
        "repository_not_approved" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "This repository is not enabled on the organization's Darkmatter installation.",
            "Contact your organization administrator to request access to this repository.",
        )
        .with_error_code(CloudAuthErrorCode::RepositoryNotApproved),
        "seat_available_for_assignment" => CloudAuthDiagnostic::new(
            CloudAuthStatus::AdminApprovalRequired,
            "An open repository seat is available under the organization's manual assignment policy.",
            "Contact your organization administrator to request access to this repository.",
        )
        .with_error_code(CloudAuthErrorCode::SeatAvailableForAssignment),
        "repository_access_denied" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "Access to this repository is denied by organization policy.",
            "Contact your organization administrator to request access to this repository.",
        )
        .with_error_code(CloudAuthErrorCode::RepositoryAccessDenied),
        "organization_already_enrolled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::OrganizationAlreadyEnrolled,
            "This organization is already enrolled under an existing immutable Darkmatter organization record.",
            "Do not purchase a duplicate organization subscription. Ask an existing organization administrator for an invite or seat assignment for this repository, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::OrganizationAlreadyEnrolled),
        "paid_seat_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::EntitlementDenied,
            "A paid repository seat is required to access this cloud repository.",
            "Ask an organization administrator to assign a paid seat (`decapod cloud members assign`) or enroll additional capacity, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::PaidSeatRequired),
        "seat_capacity_exceeded" => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "Organization paid repository seat capacity is full.",
            "Revoke an unused seat (`decapod cloud members revoke-seat`) or increase subscription capacity via `decapod cloud billing portal`, then retry.",
        )
        .with_error_code(CloudAuthErrorCode::SeatCapacityExceeded),
        "tenant_upgrade_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "This cloud organization requires a tenant schema or plan upgrade before continuing.",
            "Run `decapod cloud upgrades status` and apply the required organization upgrade (`decapod cloud upgrades request` / `apply`).",
        )
        .with_error_code(CloudAuthErrorCode::TenantUpgradeRequired),
        "tenant_upgrading" => CloudAuthDiagnostic::new(
            CloudAuthStatus::PendingFulfillment,
            "This cloud organization tenant upgrade is currently in progress.",
            "Wait for the upgrade to complete and check `decapod cloud upgrades status` before retrying.",
        )
        .with_error_code(CloudAuthErrorCode::TenantUpgrading),
        "tenant_suspended" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Unauthorized,
            "This cloud organization tenant is suspended.",
            "Inspect billing and recovery state (`decapod cloud billing portal` or `decapod cloud recovery status`) with an organization administrator.",
        )
        .with_error_code(CloudAuthErrorCode::TenantSuspended),
        "tenant_archived" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "This cloud organization tenant has been archived and is read-restricted.",
            "Confirm organization status (`decapod cloud orgs`) or initiate recovery (`decapod cloud recovery status`) if eligible.",
        )
        .with_error_code(CloudAuthErrorCode::TenantArchived),
        "org_recovery_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "Organization custody recovery is required before administrative mutations can proceed.",
            "Inspect recovery status (`decapod cloud recovery status`) or initiate recovery (`decapod cloud recovery initiate`).",
        )
        .with_error_code(CloudAuthErrorCode::OrgRecoveryRequired),
        "policy_template_conflict" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The requested cloud policy template conflicts with the organization's current revision or constraints.",
            "Inspect current templates (`decapod cloud policies list`) and retry with an updated template payload.",
        )
        .with_error_code(CloudAuthErrorCode::PolicyTemplateConflict),
        "grant_revoked" | "grant_expired" | "scope_denied" | "repo_access_denied" => {
            CloudAuthDiagnostic::new(
                CloudAuthStatus::RepositoryDenied,
                "The organization session or repository grant does not authorize this scope.",
                "Verify organization/repository access (`decapod cloud orgs`, `decapod cloud projects`) or re-establish a scoped session via `decapod cloud login --restart`.",
            )
            .with_error_code(
                CloudAuthErrorCode::from_code_str(code)
                    .unwrap_or(CloudAuthErrorCode::ScopeDenied),
            )
        }
        "provenance_origin_mismatch" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "Cloud response provenance did not match the verified service origin.",
            "Verify the configured cloud origin (`decapod cloud status`) and retry without following untrusted redirects.",
        )
        .with_error_code(CloudAuthErrorCode::ProvenanceOriginMismatch),
        "idempotency_conflict" | "idempotency_in_progress" | "version_conflict" => {
            CloudAuthDiagnostic::new(
                CloudAuthStatus::ActionRequired,
                "The cloud service reported a concurrency, version, or idempotency conflict.",
                "Inspect live cloud state before retrying with a fresh attempt or current revision.",
            )
            .with_error_code(
                CloudAuthErrorCode::from_code_str(code)
                    .unwrap_or(CloudAuthErrorCode::Conflict),
            )
        }
        "transaction_aborted" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The cloud service aborted the transaction due to serialization contention.",
            "Retry the operation after inspecting current state.",
        )
        .with_error_code(CloudAuthErrorCode::TransactionAborted),
        "capability_unsupported" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Cloud service declined this operation because the requested storage or transport capability is unsupported.",
            "Do not retry blindly or bypass Decapod surfaces. Inspect supported capabilities via `decapod capabilities --format json` or `decapod rpc --op interop.capability_contracts`.",
        )
        .with_error_code(CloudAuthErrorCode::CapabilityUnsupported)
        .with_failure_class(CloudFailureClass::AuthorizationDenied),
        "stale_cursor" | "cursor_expired" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Cloud service rejected the pagination cursor because it is stale or expired.",
            "Discard the expired cursor and start a fresh bounded read through Decapod CLI or RPC without falling back to local storage.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code).unwrap_or(CloudAuthErrorCode::StaleCursor),
        )
        .with_failure_class(CloudFailureClass::StateConflict),
        "cursor_version_mismatch" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Cloud service rejected the pagination cursor because its format version does not match the active deployment.",
            "Restart pagination from a fresh bounded read through Decapod CLI or RPC.",
        )
        .with_error_code(CloudAuthErrorCode::CursorVersionMismatch)
        .with_failure_class(CloudFailureClass::StateConflict),
        "cursor_scope_mismatch" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "The Cloud service rejected the pagination cursor because it belongs to a different repository or tenant scope.",
            "Verify the active repository binding with `decapod cloud projects` and start a fresh bounded read within the authorized scope.",
        )
        .with_error_code(CloudAuthErrorCode::CursorScopeMismatch)
        .with_failure_class(CloudFailureClass::AuthorizationDenied),
        "snapshot_changed" | "snapshot_stale" | "generation_mismatch" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Cloud read snapshot or generation changed before this operation completed.",
            "Re-read the current consistent snapshot through Decapod CLI or RPC before continuing; do not fall back to local storage.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::SnapshotChanged),
        )
        .with_failure_class(CloudFailureClass::StateConflict),
        "reference_not_found" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The requested reference was not found in the active Cloud repository scope.",
            "Re-read current graph, task, or observability references through Decapod CLI or RPC to obtain valid identifiers.",
        )
        .with_error_code(CloudAuthErrorCode::ReferenceNotFound)
        .with_failure_class(CloudFailureClass::StateConflict),
        "reference_redacted" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "The requested reference is redacted under Cloud repository or tenant access policy.",
            "Continue with non-redacted metadata or ask an organization administrator to review scope; do not attempt to bypass redaction.",
        )
        .with_error_code(CloudAuthErrorCode::ReferenceRedacted)
        .with_failure_class(CloudFailureClass::AuthorizationDenied),
        "reference_expired" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The requested Cloud reference has expired and is no longer retrievable.",
            "Re-read current state through Decapod CLI or RPC to obtain a fresh reference.",
        )
        .with_error_code(CloudAuthErrorCode::ReferenceExpired)
        .with_failure_class(CloudFailureClass::StateConflict),
        "reference_digest_mismatch" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "Reference content failed digest integrity verification and was rejected fail-closed.",
            "Discard the unverified payload and re-read authoritative state through Decapod CLI or RPC; never accept mismatched bytes.",
        )
        .with_error_code(CloudAuthErrorCode::ReferenceDigestMismatch)
        .with_failure_class(CloudFailureClass::StateConflict),
        "maintenance" | "service_maintenance" | "scheduled_maintenance" => {
            CloudAuthDiagnostic::new(
                CloudAuthStatus::ProviderUnavailable,
                "The Darkmatter service is temporarily unavailable for maintenance. Your repository binding and saved session were preserved.",
                "Wait for maintenance to finish, then retry the original command. Do not re-enroll, re-select the project, or fall back to local storage.",
            )
            .with_error_code(CloudAuthErrorCode::Maintenance)
            .with_failure_class(CloudFailureClass::Maintenance)
        }
        "service_unavailable" | "temporarily_unavailable" | "backend_unavailable" => {
            CloudAuthDiagnostic::new(
                CloudAuthStatus::ProviderUnavailable,
                "The Darkmatter service is temporarily unavailable. Your repository binding and saved session were preserved.",
                "Retry after the service recovers. Do not re-enroll, re-select the project, or fall back to local storage.",
            )
            .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
            .with_failure_class(CloudFailureClass::ServiceUnavailable)
        }
        "rate_limited" | "too_many_requests" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The Darkmatter service temporarily rate-limited this request. Your repository binding and saved session were preserved.",
            "Wait for the bounded retry window before retrying. Do not re-enroll or fall back to local storage.",
        )
        .with_error_code(CloudAuthErrorCode::RateLimited)
        .with_failure_class(CloudFailureClass::ServiceUnavailable),
        "resource_limit" | "usage_limit_exceeded" | "capacity_limit_exceeded" => {
            CloudAuthDiagnostic::new(
                CloudAuthStatus::QuotaExceeded,
                "The Darkmatter service declined this request because a repository or organization resource limit was reached.",
                "Do not blindly retry. Review capacity or account management settings in Darkmatter Settings before trying again.",
            )
            .with_error_code(CloudAuthErrorCode::ResourceLimit)
            .with_failure_class(CloudFailureClass::ResourceLimit)
        }
        "conflict" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Darkmatter service rejected this operation due to a state conflict or rolled-back precondition.",
            "Inspect live Cloud state and retry with current identifiers or revision.",
        )
        .with_error_code(CloudAuthErrorCode::Conflict)
        .with_failure_class(CloudFailureClass::StateConflict),
        "quota_exceeded" => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "The Darkmatter service declined the request because the included quota is exhausted.",
            "Do not blindly retry. Ask a billing administrator to review capacity or account management settings in Darkmatter Settings before trying again.",
        )
        .with_error_code(CloudAuthErrorCode::ResourceLimit)
        .with_failure_class(CloudFailureClass::ResourceLimit),
        "overage_cap_exhausted" => CloudAuthDiagnostic::new(
            CloudAuthStatus::OverageCapExhausted,
            "The Darkmatter service declined new billable usage because the spend cap was reached.",
            "Do not blindly retry. Ask a billing administrator to review the current spend cap in Darkmatter Settings. Already admitted tasks can still use supported terminal operations.",
        )
        .with_error_code(CloudAuthErrorCode::ResourceLimit)
        .with_failure_class(CloudFailureClass::ResourceLimit),
        "overage_not_enabled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "The included resource ceiling was reached and paid overages are not enabled for this organization ($0 surprise overages by default).",
            "Ask a billing administrator to review included limits or explicitly opt into capped paid overages in Darkmatter Settings before retrying.",
        )
        .with_error_code(CloudAuthErrorCode::OverageNotEnabled),
        "paid_overages_disabled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "Paid overage opt-in is currently disabled on this Darkmatter deployment.",
            "Included usage ceilings remain enforced with $0 surprise overages; contact support or retry after paid overages are enabled.",
        )
        .with_error_code(CloudAuthErrorCode::PaidOveragesDisabled),
        "live_sale_disabled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "Live self-serve billing checkout is currently disabled for this account on this Darkmatter deployment.",
            "Inspect current organization enrollment (`decapod cloud orgs`) or contact Darkmatter support.",
        )
        .with_error_code(CloudAuthErrorCode::LiveSaleDisabled),
        "provider_disabled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderDisabled,
            "This sign-in provider is disabled for the cloud deployment.",
            "Choose an enabled provider on the Darkmatter Pro sign-in page.",
        ),
        "entitlement_denied" => CloudAuthDiagnostic::new(
            CloudAuthStatus::EntitlementDenied,
            "The service denied repository entitlement for this account.",
            "Ask the account owner to assign or restore a seat for this repository, then retry.",
        ),
        "device_revoked" | "device_key_expired" | "device_not_enrolled" => CloudAuthDiagnostic::new(
            CloudAuthStatus::DeviceRevoked,
            "This enrolled device key has been revoked or expired on the cloud service.",
            "Run `decapod cloud revoke` to clear local device state, then `decapod cloud login --restart` to enroll a fresh device key.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::DeviceRevoked),
        ),
        "billing_binding_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "This cloud organization does not have an active billing customer binding yet.",
            format!(
                "Complete organization subscription enrollment at {enroll_url} or in Organization Admin before accessing the billing portal or managing subscriptions."
            ),
        )
        .with_enrollment_url(enroll_url)
        .with_error_code(CloudAuthErrorCode::BillingBindingRequired),
        "entitlement_required"
        | "organization_seat_required"
        | "seat_required"
        | "seat_unassigned"
        | "account_setup_required"
        | "identity_link_required"
        | "quote_confirmation_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The service has not confirmed the repository account entitlement.",
            format!(
                "Complete repository enrollment at {enroll_url} if this repository is not yet enrolled, or ask your organization administrator to assign a seat (no Admin setup wizard is required), then retry. Payment or browser completion alone does not establish access."
            ),
        )
        .with_enrollment_url(enroll_url),
        "authorization_denied" | "repository_not_authorized" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "The service denied access to this repository.",
            "Run `decapod cloud projects` and explicitly select the intended project with `decapod cloud project use`, or ask its administrator to review access.",
        ),
        "outcome_unknown" => CloudAuthDiagnostic::new(
            CloudAuthStatus::RestartRequired,
            "A prior sign-in or refresh has an uncertain outcome. Its one-time request was not repeated.",
            RESTART,
        ),
        "flow_expired" | "flow_not_found" | "invalid_flow_state" => CloudAuthDiagnostic::new(
            CloudAuthStatus::Expired,
            "The pending sign-in can no longer be completed.",
            RESTART,
        ),
        "device_proof_required" => CloudAuthDiagnostic::new(
            CloudAuthStatus::KeyLost,
            "Strict request proof policy requires an active local device proof signer.",
            "Retry with an enrolled device key or run `decapod cloud login --restart`.",
        )
        .with_error_code(CloudAuthErrorCode::DpopProofRequired),
        "invalid_dpop_proof"
        | "use_dpop_nonce"
        | "dpop_replay"
        | "invalid_binding"
        | "dpop_proof_required"
        | "missing_dpop_proof"
        | "dpop_nonce_mismatch"
        | "dpop_clock_skew"
        | "dpop_ath_mismatch"
        | "dpop_htu_mismatch"
        | "dpop_htm_mismatch"
        | "dpop_jkt_mismatch"
        | "dpop_aud_mismatch"
        | "dpop_body_mismatch"
        | "dpop_target_mismatch"
        | "dpop_request_integrity_mismatch"
        | "dpop_request_integrity_required"
        | "invalid_request_integrity"
        | "dpop_origin_mismatch"
        | "dpop_scope_mismatch"
        | "dpop_session_binding_required"
        | "stolen_bearer" => CloudAuthDiagnostic::new(
            CloudAuthStatus::AuthRequired,
            "The service rejected the request DPoP proof, payload/target integrity binding, session binding, or replay nonce.",
            "Retry the command with a fresh signed proof; if the device key was rotated or revoked, run `decapod cloud login --restart`.",
        )
        .with_error_code(
            CloudAuthErrorCode::from_code_str(code)
                .unwrap_or(CloudAuthErrorCode::InvalidDpopProof),
        ),
        "invalid_token"
        | "session_expired"
        | "session_revoked"
        | "session_not_found"
        | "bad_jwt"
        | "invalid_grant"
        | "refresh_token_not_found"
        | "refresh_token_already_used"
        | "refresh_reuse_detected"
        | "expired_credential" => {
            let mut diag = CloudAuthDiagnostic::new(
                CloudAuthStatus::Revoked,
                "The service rejected the managed session.",
                RESTART,
            );
            if let Some(err_code) = CloudAuthErrorCode::from_code_str(code) {
                diag = diag.with_error_code(err_code);
            }
            diag
        }
        _ => return None,
    };
    Some(diagnostic)
}

fn enrich_diagnostic_from_disposition(
    mut diag: CloudAuthDiagnostic,
    disposition: &memoria_core::data_handler::OperationalDisposition,
    operation_kind: memoria_core::data_handler::OperationKind,
) -> CloudAuthDiagnostic {
    if let Some(secs) = disposition.retry_after_seconds() {
        diag = diag.with_retry_after_seconds(secs);
        if secs > 0
            && !diag.next_action.contains("Wait at least")
            && !diag.next_action.contains("retry after")
        {
            diag.next_action
                .push_str(&format!(" Wait at least {secs}s before retrying."));
        }
    }
    if let Some(req_id) = disposition
        .request_id()
        .or_else(|| disposition.attempt_id())
    {
        diag = diag.with_request_id(req_id);
    }
    if operation_kind == memoria_core::data_handler::OperationKind::Read
        && disposition.outcome_class()
            == memoria_core::data_handler::ServiceOutcomeClass::TransientUnavailable
        && diag.failure_class == Some(CloudFailureClass::ServiceUnavailable)
    {
        diag = diag.with_failure_class(CloudFailureClass::RetryableRead);
    }
    diag.with_resolved_failure_class()
}

pub fn transport_error(error: memoria_core::data_handler::DactylError) -> DecapodError {
    transport_error_for_repository(error, None)
}

pub fn transport_error_for_repository(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
) -> DecapodError {
    transport_error_for_operation(
        error,
        repo_slug,
        memoria_core::data_handler::OperationKind::Write,
    )
}

pub fn transport_error_for_read(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
) -> DecapodError {
    transport_error_for_operation(
        error,
        repo_slug,
        memoria_core::data_handler::OperationKind::Read,
    )
}

pub fn transport_error_for_operation(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
    operation_kind: memoria_core::data_handler::OperationKind,
) -> DecapodError {
    transport_error_ref_for_operation(&error, repo_slug, operation_kind)
}

pub fn transport_error_ref_for_operation(
    error: &memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
    operation_kind: memoria_core::data_handler::OperationKind,
) -> DecapodError {
    transport_error_for_operation_with_metadata(error, repo_slug, operation_kind, None)
}

pub fn transport_error_for_operation_with_metadata(
    error: &memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
    operation_kind: memoria_core::data_handler::OperationKind,
    metadata: Option<&memoria_core::data_handler::CloudResponseMetadata>,
) -> DecapodError {
    use memoria_core::data_handler::{AdapterErrorKind, OperationKind, ServiceOutcomeClass};

    let disposition = error.operational_disposition_with_context(operation_kind, None, metadata);
    let outcome_class = disposition.outcome_class();
    // Post-dispatch uncertain mutations must never be downgraded into a generic
    // auth restart or blindly replayed. Surface stable request identity and
    // require authoritative readback reconciliation.
    if outcome_class == ServiceOutcomeClass::UncertainOutcome
        && matches!(operation_kind, OperationKind::Write | OperationKind::Schema)
    {
        let mut msg = "The Cloud mutation failed after dispatch or returned an uncertain outcome; Decapod did not retry it automatically and did not claim completion.".to_string();
        if let Some(req_id) = disposition
            .request_id()
            .or_else(|| disposition.attempt_id())
        {
            msg.push_str(&format!(" (request_id: {req_id})"));
        }
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::OutcomeUnknown,
            msg,
            "Perform authoritative Cloud readback using the preserved request or operation identity before retrying so the mutation is not applied twice. Never fall back to local storage.",
        )
        .with_error_code(CloudAuthErrorCode::OutcomeUnknown)
        .with_failure_class(CloudFailureClass::UnknownMutationOutcome)
        .with_readback_required(true);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            operation_kind,
        ));
    }

    let status_header = metadata
        .and_then(|m| m.cloud_header("decapod-cloud-status"))
        .map(|s| s.trim().to_ascii_lowercase());
    let is_maintenance = matches!(
        disposition.code(),
        Some("maintenance" | "service_maintenance" | "scheduled_maintenance")
    ) || matches!(
        status_header.as_deref(),
        Some("maintenance" | "service_maintenance" | "scheduled_maintenance")
    );
    let is_explicit_transient_gateway_refusal = (is_maintenance
        || matches!(
            disposition.code().or_else(|| error.adapter_code()),
            Some("service_unavailable" | "temporarily_unavailable" | "rate_limited")
        ))
        && matches!(
            disposition.error_kind().or_else(|| error.adapter_kind()),
            Some(AdapterErrorKind::Unavailable | AdapterErrorKind::RateLimited)
        );

    // Explicit maintenance/service_unavailable/rate_limited gateway refusals
    // preserve committed Cloud state and saved sessions without false
    // unknown-mutation escalation.
    if is_maintenance && disposition.code() != Some("outcome_unknown") {
        let retry_hint = disposition
            .retry_after_seconds()
            .map(|s| format!(" Wait at least {s}s before retrying."))
            .unwrap_or_default();
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The Darkmatter service is temporarily unavailable for maintenance. Your repository binding and saved session were preserved.",
            format!(
                "Retry after maintenance completes.{retry_hint} Do not re-enroll, re-select the project, or fall back to local storage."
            ),
        )
        .with_error_code(CloudAuthErrorCode::Maintenance)
        .with_failure_class(CloudFailureClass::Maintenance);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            operation_kind,
        ));
    }

    if let Some(code) = disposition.code().or_else(|| error.adapter_code())
        && let Some(diagnostic) = diagnostic_for_status_code(code, repo_slug)
    {
        return DecapodError::CloudAuth(
            enrich_diagnostic_from_disposition(diagnostic, &disposition, operation_kind)
                .sanitized(),
        );
    }

    let effective_outcome = if is_explicit_transient_gateway_refusal {
        ServiceOutcomeClass::TransientUnavailable
    } else {
        outcome_class
    };

    match effective_outcome {
        ServiceOutcomeClass::UncertainOutcome => {
            let mut msg = "The Cloud operation failed after dispatch or returned an uncertain outcome; Decapod did not retry it automatically.".to_string();
            if let Some(req_id) = disposition
                .request_id()
                .or_else(|| disposition.attempt_id())
            {
                msg.push_str(&format!(" (request_id: {req_id})"));
            }
            let diag = CloudAuthDiagnostic::new(
                CloudAuthStatus::OutcomeUnknown,
                msg,
                "Inspect live Cloud state before retrying so a mutating effect is not applied twice.",
            )
            .with_error_code(CloudAuthErrorCode::OutcomeUnknown)
            .with_failure_class(CloudFailureClass::UnknownMutationOutcome)
            .with_readback_required(true);
            return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
                diag,
                &disposition,
                operation_kind,
            ));
        }
        ServiceOutcomeClass::StaleStateRequiresFreshRead => {
            let diag = CloudAuthDiagnostic::new(
                CloudAuthStatus::ActionRequired,
                "The Darkmatter service rejected this operation due to a state conflict or rolled-back precondition.",
                "Inspect live Cloud state and retry with current identifiers or revision.",
            )
            .with_error_code(CloudAuthErrorCode::Conflict)
            .with_failure_class(CloudFailureClass::StateConflict);
            return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
                diag,
                &disposition,
                operation_kind,
            ));
        }
        ServiceOutcomeClass::TransientUnavailable => {
            let retry_hint = disposition
                .retry_after_seconds()
                .map(|s| format!(" Wait at least {s}s before retrying."))
                .unwrap_or_default();
            let is_maintenance = matches!(
                disposition.code(),
                Some("maintenance" | "service_maintenance" | "scheduled_maintenance")
            );
            let diag = if is_maintenance {
                CloudAuthDiagnostic::new(
                    CloudAuthStatus::ProviderUnavailable,
                    "The Darkmatter service is temporarily unavailable for maintenance. Your repository binding and saved session were preserved.",
                    format!(
                        "Retry after maintenance completes.{retry_hint} Do not re-enroll, re-select the project, or fall back to local storage."
                    ),
                )
                .with_error_code(CloudAuthErrorCode::Maintenance)
                .with_failure_class(CloudFailureClass::Maintenance)
            } else if operation_kind == OperationKind::Read {
                match disposition.error_kind() {
                    Some(AdapterErrorKind::RateLimited) => CloudAuthDiagnostic::new(
                        CloudAuthStatus::ProviderUnavailable,
                        "The Darkmatter service temporarily rate-limited this read request. Your repository binding and saved session were preserved.",
                        format!(
                            "Safe read retry is allowed after the bounded retry window.{retry_hint} Do not re-enroll or fall back to local storage."
                        ),
                    )
                    .with_error_code(CloudAuthErrorCode::RateLimited)
                    .with_failure_class(CloudFailureClass::RetryableRead),
                    Some(AdapterErrorKind::Timeout | AdapterErrorKind::Transport) => {
                        CloudAuthDiagnostic::new(
                            CloudAuthStatus::Offline,
                            "The Darkmatter service could not be reached within the bounded read request. Your repository binding and saved session were preserved.",
                            format!(
                                "Restore connectivity and retry the read operation.{retry_hint} No Cloud operation was redirected to local storage."
                            ),
                        )
                        .with_error_code(CloudAuthErrorCode::RetryableRead)
                        .with_failure_class(CloudFailureClass::RetryableRead)
                    }
                    _ => CloudAuthDiagnostic::new(
                        CloudAuthStatus::ProviderUnavailable,
                        "The Darkmatter service is temporarily unavailable for this read request. Your repository binding and saved session were preserved.",
                        format!(
                            "Safe read retry is allowed once the service recovers.{retry_hint} Do not re-enroll, re-select the project, or fall back to local storage."
                        ),
                    )
                    .with_error_code(CloudAuthErrorCode::RetryableRead)
                    .with_failure_class(CloudFailureClass::RetryableRead),
                }
            } else {
                match disposition.error_kind() {
                    Some(AdapterErrorKind::RateLimited) => CloudAuthDiagnostic::new(
                        CloudAuthStatus::ProviderUnavailable,
                        "The Darkmatter service temporarily rate-limited this request before commit. Your repository binding and saved session were preserved.",
                        format!(
                            "Retry after the bounded rate-limit window.{retry_hint} Do not re-enroll or fall back to local storage."
                        ),
                    )
                    .with_error_code(CloudAuthErrorCode::RateLimited)
                    .with_failure_class(CloudFailureClass::ServiceUnavailable),
                    Some(AdapterErrorKind::Timeout | AdapterErrorKind::Transport) => {
                        CloudAuthDiagnostic::new(
                            CloudAuthStatus::Offline,
                            "The Darkmatter service could not be reached before dispatch. Your repository binding and saved session were preserved.",
                            format!(
                                "Restore connectivity and retry.{retry_hint} No Cloud data operation was retried automatically or redirected to local storage."
                            ),
                        )
                        .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
                        .with_failure_class(CloudFailureClass::ServiceUnavailable)
                    }
                    _ => CloudAuthDiagnostic::new(
                        CloudAuthStatus::ProviderUnavailable,
                        "The Darkmatter service is temporarily unavailable. Your repository binding and saved session were preserved.",
                        format!(
                            "Retry after the service recovers.{retry_hint} Do not re-enroll, re-select the project, or fall back to local storage."
                        ),
                    )
                    .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
                    .with_failure_class(CloudFailureClass::ServiceUnavailable),
                }
            };
            return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
                diag,
                &disposition,
                operation_kind,
            ));
        }
        ServiceOutcomeClass::DeniedOrCapacityLimited => {}
    }

    let diag = match error {
        memoria_core::data_handler::DactylError::Adapter {
            kind: AdapterErrorKind::Authentication,
            ..
        } => CloudAuthDiagnostic::new(
            CloudAuthStatus::AuthRequired,
            "The Darkmatter service requires a valid authenticated session.",
            RESTART,
        )
        .with_failure_class(CloudFailureClass::AuthenticationRequired),
        memoria_core::data_handler::DactylError::Adapter {
            kind: AdapterErrorKind::Authorization,
            ..
        } => CloudAuthDiagnostic::new(
            CloudAuthStatus::RepositoryDenied,
            "The Darkmatter service denied this account or repository operation.",
            "Ask the account owner or organization administrator to review access, then retry.",
        )
        .with_failure_class(CloudFailureClass::AuthorizationDenied),
        memoria_core::data_handler::DactylError::Adapter {
            kind: AdapterErrorKind::Quota,
            ..
        } => CloudAuthDiagnostic::new(
            CloudAuthStatus::QuotaExceeded,
            "The Darkmatter service declined the request because a resource, quota, or payload limit was exceeded.",
            "Do not blindly retry. Ask a billing administrator to review capacity or account management settings in Darkmatter Settings before trying again.",
        )
        .with_error_code(CloudAuthErrorCode::ResourceLimit)
        .with_failure_class(CloudFailureClass::ResourceLimit),
        memoria_core::data_handler::DactylError::Adapter {
            kind: AdapterErrorKind::Timeout | AdapterErrorKind::Transport,
            ..
        } => CloudAuthDiagnostic::new(
            CloudAuthStatus::Offline,
            "The Darkmatter service could not be reached within the bounded request. Your repository binding and saved session were preserved.",
            "Restore connectivity and retry. No Cloud data operation was retried or redirected to local storage.",
        )
        .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
        .with_failure_class(CloudFailureClass::ServiceUnavailable),
        _ => CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The Darkmatter service did not return a supported successful response. Your repository binding and saved session were preserved.",
            "Retry after the service is available. Do not re-enroll or fall back to local storage.",
        )
        .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
        .with_failure_class(CloudFailureClass::ServiceUnavailable),
    };
    DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
        diag,
        &disposition,
        operation_kind,
    ))
}

#[cfg(feature = "supabase-cloud")]
fn bearer_aal2_claim(token: &str) -> Option<bool> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let decoded = crate::core::cloud_dpop::base64url_decode(payload).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    if let Some(aal) = json.get("aal").and_then(|v| v.as_str()) {
        Some(aal.eq_ignore_ascii_case("aal2"))
    } else {
        // JWTs without an `aal` claim have not established AAL2 step-up.
        Some(false)
    }
}

#[cfg(all(test, feature = "supabase-cloud"))]
pub(crate) fn admin_transport_error(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
    mutating: bool,
    aal2_gated: bool,
    bearer: Option<&str>,
) -> DecapodError {
    admin_transport_error_with_metadata(error, repo_slug, mutating, aal2_gated, bearer, None)
}

#[cfg(feature = "supabase-cloud")]
pub(crate) fn admin_transport_error_with_metadata(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
    mutating: bool,
    aal2_gated: bool,
    bearer: Option<&str>,
    metadata: Option<&memoria_core::data_handler::CloudResponseMetadata>,
) -> DecapodError {
    use memoria_core::data_handler::{
        AdapterErrorKind, MutationOutcome, OperationKind, ServiceOutcomeClass,
    };

    let op_kind = if mutating {
        OperationKind::Write
    } else {
        OperationKind::Read
    };
    let disposition = error.operational_disposition_with_context(op_kind, None, metadata);
    if mutating
        && (disposition.outcome_class() == ServiceOutcomeClass::UncertainOutcome
            || disposition.code() == Some("outcome_unknown")
            || (disposition.code().is_none()
                && disposition.mutation_outcome() != Some(MutationOutcome::NotAttempted)
                && matches!(
                    disposition.error_kind(),
                    Some(
                        AdapterErrorKind::Transport
                            | AdapterErrorKind::Timeout
                            | AdapterErrorKind::Unavailable
                    )
                )))
    {
        let mut msg = "The Cloud admin mutation failed after dispatch or returned an uncertain outcome; Decapod did not retry it automatically and did not claim completion.".to_string();
        if let Some(req_id) = disposition
            .request_id()
            .or_else(|| disposition.attempt_id())
        {
            msg.push_str(&format!(" (request_id: {req_id})"));
        }
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::OutcomeUnknown,
            msg,
            "Inspect live Cloud state (`decapod cloud orgs`, `decapod cloud members list`, `decapod cloud invites list`) before retrying so the change is not applied twice.",
        )
        .with_error_code(CloudAuthErrorCode::OutcomeUnknown)
        .with_failure_class(CloudFailureClass::UnknownMutationOutcome)
        .with_readback_required(true);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            op_kind,
        ));
    }

    let status_header = metadata
        .and_then(|m| m.cloud_header("decapod-cloud-status"))
        .map(|s| s.trim().to_ascii_lowercase());
    let is_maintenance = matches!(
        disposition.code(),
        Some("maintenance" | "service_maintenance" | "scheduled_maintenance")
    ) || matches!(
        status_header.as_deref(),
        Some("maintenance" | "service_maintenance" | "scheduled_maintenance")
    );
    if is_maintenance && disposition.code() != Some("outcome_unknown") {
        return transport_error_for_operation_with_metadata(&error, repo_slug, op_kind, metadata);
    }

    if !mutating
        && disposition.code() == Some("outcome_unknown")
        && disposition.error_kind() == Some(AdapterErrorKind::Unavailable)
    {
        return DecapodError::CloudAuth(CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The cloud service reported that this read-only billing or admin endpoint is currently unavailable.",
            "Retry later or inspect organization status in Darkmatter Settings.",
        ));
    }

    if let Some(code) = disposition.code().or_else(|| error.adapter_code())
        && let Some(diagnostic) = diagnostic_for_status_code(code, repo_slug)
    {
        return DecapodError::CloudAuth(
            enrich_diagnostic_from_disposition(diagnostic, &disposition, op_kind).sanitized(),
        );
    }

    if disposition.error_kind() == Some(AdapterErrorKind::Authorization)
        && disposition.code().is_none()
    {
        if aal2_gated && bearer.and_then(bearer_aal2_claim) != Some(true) {
            let mfa_url = crate::core::cloud_mfa::mfa_handoff_url(repo_slug);
            let diag = CloudAuthDiagnostic::new(
                CloudAuthStatus::MfaRequired,
                "This privileged Cloud admin mutation requires account-level AAL2 MFA step-up (`mfa_step_up_required`) or organization administrator authorization.",
                format!(
                    "Complete AAL2 MFA verification in the browser at {mfa_url} (keep setup keys and codes out of terminal/agent output), then run `decapod cloud login --format json` and retry your original command."
                ),
            )
            .with_authorization_url(mfa_url)
            .with_error_code(CloudAuthErrorCode::MfaStepUpRequired)
            .with_failure_class(CloudFailureClass::AuthenticationRequired);
            return DecapodError::CloudAuth(
                enrich_diagnostic_from_disposition(diag, &disposition, op_kind).sanitized(),
            );
        }
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::Unauthorized,
            "Organization administrator or owner authorization is required for this Cloud admin operation.",
            "Ask an organization administrator or owner to grant permission or perform this operation.",
        )
        .with_error_code(CloudAuthErrorCode::AdminRequired)
        .with_failure_class(CloudFailureClass::AuthorizationDenied);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            op_kind,
        ));
    }

    if disposition.outcome_class() == ServiceOutcomeClass::StaleStateRequiresFreshRead
        && disposition.error_kind() == Some(AdapterErrorKind::Conflict)
        && disposition.code().is_none()
    {
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The Darkmatter service rejected this operation due to a state conflict (such as a stale membership revision, protected owner, or duplicate pending invite).",
            "Refresh live state (`decapod cloud orgs`, `decapod cloud members list`, `decapod cloud invites list`) and retry with current identifiers/revision.",
        )
        .with_error_code(CloudAuthErrorCode::Conflict)
        .with_failure_class(CloudFailureClass::StateConflict);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            op_kind,
        ));
    }

    if disposition.error_kind() == Some(AdapterErrorKind::NotFound)
        && matches!(disposition.code(), None | Some("not_found"))
    {
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::ActionRequired,
            "The requested Darkmatter organization, member, invitation, link intent, or project was not found.",
            "List live Cloud resources first (`decapod cloud orgs`, `decapod cloud members list`, `decapod cloud invites list`) and retry with an existing UUID.",
        )
        .with_error_code(CloudAuthErrorCode::NotFound);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            op_kind,
        ));
    }

    transport_error_for_operation_with_metadata(&error, repo_slug, op_kind, metadata)
}

#[cfg(feature = "supabase-cloud")]
fn secrets(
    bootstrap: &Bootstrap,
) -> Result<memoria_core::data_handler::AuthenticationSecrets, DecapodError> {
    // The registry API supports private persistence through its Serde contract.
    // Restore the caller-owned record; Dactyl validates it before transport.
    serde_json::from_value(serde_json::json!({
        "verifier": bootstrap.pkce_verifier,
        "poll_secret": bootstrap.poll_secret,
    }))
    .map_err(|_| DecapodError::SessionError("Invalid private cloud sign-in record".into()))
}

/// Whether a one-time refresh/exchange failure is guaranteed to have failed
/// before consuming the one-time token (pre-dispatch connect failure or
/// explicit temporary service unavailability / maintenance / rate limit).
#[cfg(feature = "supabase-cloud")]
fn is_transient_unconsumed_auth_error(error: &memoria_core::data_handler::DactylError) -> bool {
    if error.adapter_code() == Some("outcome_unknown") {
        return false;
    }
    let disposition =
        error.operational_disposition(memoria_core::data_handler::OperationKind::Write);
    disposition.outcome_class()
        == memoria_core::data_handler::ServiceOutcomeClass::TransientUnavailable
        && disposition.mutation_outcome()
            == Some(memoria_core::data_handler::MutationOutcome::NotAttempted)
}

#[cfg(feature = "supabase-cloud")]
fn one_time_error(
    error: memoria_core::data_handler::DactylError,
    repo_slug: Option<&str>,
) -> DecapodError {
    if is_transient_unconsumed_auth_error(&error) {
        let diag = CloudAuthDiagnostic::new(
            CloudAuthStatus::ProviderUnavailable,
            "The Darkmatter service is temporarily unavailable before session refresh completed. Your repository binding and saved session were preserved.",
            "Retry once the Darkmatter service recovers. Do not re-enroll, re-select the project, or fall back to local storage.",
        )
        .with_error_code(CloudAuthErrorCode::ServiceUnavailable)
        .with_failure_class(CloudFailureClass::ServiceUnavailable);
        let disposition =
            error.operational_disposition(memoria_core::data_handler::OperationKind::Write);
        return DecapodError::CloudAuth(enrich_diagnostic_from_disposition(
            diag,
            &disposition,
            memoria_core::data_handler::OperationKind::Write,
        ));
    }
    if matches!(
        error.adapter_kind(),
        Some(
            memoria_core::data_handler::AdapterErrorKind::Transport
                | memoria_core::data_handler::AdapterErrorKind::Timeout
                | memoria_core::data_handler::AdapterErrorKind::Protocol
                | memoria_core::data_handler::AdapterErrorKind::Unavailable
        )
    ) {
        restart_required()
    } else {
        transport_error_for_repository(error, repo_slug)
    }
}

#[cfg(feature = "supabase-cloud")]
fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[cfg(feature = "supabase-cloud")]
fn managed_session(
    session: memoria_core::data_handler::UserSession,
) -> Result<Session, DecapodError> {
    let expires_at = i64::try_from(session.expires_at_unix).map_err(|_| {
        diagnostic(
            CloudAuthStatus::ProviderUnavailable,
            "The service returned an invalid session expiry.",
            RESTART,
        )
    })?;
    if expires_at <= now() {
        return Err(diagnostic(
            CloudAuthStatus::Expired,
            "The service returned an expired session.",
            RESTART,
        ));
    }
    Ok(Session {
        access_token: session.access_token,
        refresh_token: Some(session.refresh_token),
        expires_at,
    })
}

#[cfg(feature = "supabase-cloud")]
fn handoff_expiry(value: &str) -> Result<i64, DecapodError> {
    let expiry = crate::core::time::parse_rfc3339(value)
        .map_err(|_| {
            diagnostic(
                CloudAuthStatus::ProviderUnavailable,
                "The service returned an invalid sign-in expiry.",
                RESTART,
            )
        })?
        .unix_timestamp();
    if expiry <= now() || expiry > now().saturating_add(30 * 60) {
        return Err(diagnostic(
            CloudAuthStatus::Expired,
            "The service returned an expired or unsupported sign-in lifetime.",
            RESTART,
        ));
    }
    Ok(expiry)
}

#[cfg(feature = "supabase-cloud")]
fn pending(bootstrap: &Bootstrap) -> DecapodError {
    // The validated one-time browser handoff is intentionally shown to the
    // human. Access tokens, refresh tokens, verifier and polling secret are not.
    let Some(url) = bootstrap.browser_url.as_deref() else {
        return restart_required();
    };
    DecapodError::CloudAuth(
        CloudAuthDiagnostic::new(
            CloudAuthStatus::OnboardingPending,
            "Sign in once to connect this repository. Your agent will take it from here.",
            "Agent: share authorization_url with the user, then run `decapod cloud login --format json` every 2 seconds for up to 5 minutes. Continue the original task as soon as sign-in completes, without waiting for another user message. Preserve the saved connection if still pending. The user does not need another CLI command.",
        )
        .with_authorization_url(url),
    )
}

#[cfg(feature = "supabase-cloud")]
fn context(
    origin: &str,
    identity: &RepositoryIdentity,
    session: &Session,
) -> Result<StorageContext, DecapodError> {
    StorageContext::from_route(
        BackendRoute::cloud(identity.clone(), origin)?,
        Some(&session.access_token),
    )?
    .with_cloud_datastore(CloudDatastore::Managed)
}

#[cfg(feature = "supabase-cloud")]
fn persist_restart(guard: &mut SessionGuard, mut state: SessionState) -> Result<(), DecapodError> {
    state.phase = Phase::RestartRequired;
    guard.replace(state)
}

#[cfg(feature = "supabase-cloud")]
fn terminal_session_error(error: &memoria_core::data_handler::DactylError) -> bool {
    error.adapter_kind() == Some(memoria_core::data_handler::AdapterErrorKind::Authentication)
        || matches!(
            error.adapter_code(),
            Some("flow_expired" | "flow_not_found" | "invalid_flow_state")
        )
}

/// Stop reusing a credential explicitly rejected by a data operation. Compare
/// under the same refresh lock, so an old in-flight response cannot invalidate
/// a credential that a concurrent command has already rotated successfully.
pub fn record_rejected_credential(
    project_root: &Path,
    context: &StorageContext,
) -> Result<(), DecapodError> {
    let Some(origin) = context.route().cloud_uri() else {
        return Ok(());
    };
    // Data routing may use a server project reference. Credential custody is
    // still scoped to the original Git checkout, not that routing reference.
    let identity = crate::core::repo_identity::resolve_repository_identity(project_root)?;
    let Some(rejected) = context.bearer() else {
        return Ok(());
    };
    let routed = match context.route() {
        crate::core::backend::BackendRoute::Cloud { repository, .. } => {
            repository.canonical_name.as_str()
        }
        _ => identity.canonical_name.as_str(),
    };
    record_rejected_credential_for_identity(
        project_root,
        origin,
        &identity.canonical_name,
        routed,
        rejected,
    )
}

/// Mark a rejected credential `RestartRequired` for an explicit checkout identity
/// and routed project scope (used by unified Memoria Cloud transport without
/// imposing a Git remote gate).
pub fn record_rejected_credential_for_identity(
    project_root: &Path,
    origin: &str,
    identity_canonical: &str,
    routed_canonical: &str,
    rejected: &str,
) -> Result<(), DecapodError> {
    let store = SessionStore::for_project(origin, identity_canonical, project_root)?;
    let mut guard = store.lock(LOCK_TIMEOUT)?;
    let mut state = guard.state().clone();
    if state
        .session
        .as_ref()
        .is_some_and(|session| session.access_token == rejected)
    {
        let _ = store.clear_origin_session(Some(rejected));
        state.phase = crate::core::cloud_session::Phase::RestartRequired;
        guard.replace(state)?;
    }
    #[cfg(not(feature = "supabase-cloud"))]
    let _ = routed_canonical;
    #[cfg(feature = "supabase-cloud")]
    {
        let matched_repo = guard
            .device_session(identity_canonical)?
            .is_some_and(|session| session.access_token == rejected);
        let matched_routed = routed_canonical != identity_canonical
            && guard
                .device_session(routed_canonical)?
                .is_some_and(|session| session.access_token == rejected);
        if matched_repo || matched_routed {
            guard.clear_device_session()?;
        }
    }
    Ok(())
}

/// Called by both initialization and normal cloud commands. A new invocation
/// polls an existing handoff even when stdin is not a terminal. One invocation
/// performs at most one status check and never sleeps or repeats a mutation.
#[cfg(feature = "supabase-cloud")]
fn acquire(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
) -> Result<(memoria_core::data_handler::CloudConnector, SessionGuard), DecapodError> {
    let (connector, guard, _meta) = acquire_with_metadata(project_root, identity, restart)?;
    Ok((connector, guard))
}

#[cfg(feature = "supabase-cloud")]
fn acquire_with_metadata(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
) -> Result<
    (
        memoria_core::data_handler::CloudConnector,
        SessionGuard,
        memoria_core::data_handler::CloudResponseMetadata,
    ),
    DecapodError,
> {
    let (connector, guard, meta, _freshly_exchanged) =
        acquire_for_journey(project_root, identity, restart, false)?;
    Ok((connector, guard, meta))
}

#[cfg(feature = "supabase-cloud")]
fn uses_contributor_admission(project_root: &Path) -> bool {
    // The explicit init path owns first-purchaser setup. A checkout with a
    // committed project configuration uses the exact-repository contributor path.
    crate::core::cloud_workspace::is_cloud_project(project_root)
        && std::process::Command::new("git")
            .current_dir(project_root)
            .args(["cat-file", "-e", "HEAD:.decapod/config.toml"])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
}

#[cfg(feature = "supabase-cloud")]
fn acquire_for_journey(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
    contributor: bool,
) -> Result<
    (
        memoria_core::data_handler::CloudConnector,
        SessionGuard,
        memoria_core::data_handler::CloudResponseMetadata,
        bool,
    ),
    DecapodError,
> {
    let mut freshly_exchanged = false;
    let selected = selected_origin()?;
    let (connector, discover_meta) =
        memoria_core::data_handler::CloudConnector::discover_with_metadata(&selected)
            .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
    let mut connector = attach_read_retry_budget(connector);
    if let Some(signer) = crate::core::cloud_dpop::active_request_proof_signer(
        connector.origin(),
        &identity.canonical_name,
        project_root,
    ) {
        connector = connector.with_proof_signer(signer);
    }
    let store =
        SessionStore::for_project(connector.origin(), &identity.canonical_name, project_root)?;
    let mut guard = store.lock(LOCK_TIMEOUT)?;
    if restart {
        guard.clear_for_restart()?;
    }
    let mut state = guard.state().clone();
    if state.phase == Phase::RestartRequired {
        return Err(restart_required());
    }

    // Reuse an authenticated machine-wide human session for the exact same
    // verified Cloud origin when initializing a new repository on this machine.
    // Reusing an identity session never establishes repository authorization;
    // the server verifies access for this repository immediately afterward.
    if !restart
        && state.phase == Phase::Empty
        && state.session.is_none()
        && state.bootstrap.is_none()
        && let Ok(Some(reused)) = store.load_origin_session()
        && reused.expires_at > now().saturating_add(REFRESH_LEAD_SECONDS)
    {
        state.session = Some(reused);
        state.phase = Phase::Ready;
        guard.replace(state.clone())?;
    }

    if state
        .session
        .as_ref()
        .is_some_and(|s| s.expires_at <= now().saturating_add(REFRESH_LEAD_SECONDS))
    {
        let refresh = state.session.as_ref().and_then(|s| s.refresh_token.clone());
        if let Some(refresh) = refresh {
            let following_phase = if state.bootstrap.is_some() {
                Phase::CheckingReadiness
            } else {
                Phase::Ready
            };
            state.phase = Phase::Refreshing;
            guard.replace(state.clone())?;
            let current_access_token = state
                .session
                .as_ref()
                .map(|s| s.access_token.clone())
                .unwrap_or_default();
            let mut preserve_session_on_transient = false;
            let refreshed = if crate::core::cloud_dpop::is_dpop_refresh_token(&refresh) {
                refresh_device_session_with_connector(
                    &connector,
                    project_root,
                    identity,
                    &current_access_token,
                    &refresh,
                )
                .map_err(|err| match err {
                    DpopStepError::Dactyl(error) => {
                        preserve_session_on_transient = is_transient_unconsumed_auth_error(&error);
                        one_time_error(error, Some(&identity.canonical_name))
                    }
                    DpopStepError::Decapod(error) => error,
                })
            } else {
                connector
                    .refresh_session(&refresh)
                    .map_err(|error| {
                        preserve_session_on_transient = is_transient_unconsumed_auth_error(&error);
                        one_time_error(error, Some(&identity.canonical_name))
                    })
                    .and_then(managed_session)
            };
            match refreshed {
                Ok(session) => {
                    // Persist a received rotation before any subsequent call.
                    state.session = Some(session);
                    state.phase = following_phase;
                    guard.replace(state.clone())?;
                }
                Err(error) => {
                    if preserve_session_on_transient {
                        // The service was temporarily unavailable before the
                        // refresh token was consumed; restore the prior phase so
                        // the existing session can resume once Cloud recovers.
                        state.phase = following_phase;
                        guard.replace(state)?;
                    } else {
                        persist_restart(&mut guard, state)?;
                    }
                    return Err(error);
                }
            }
        } else {
            // A known-expired credential without refresh capability has no
            // uncertain server mutation to recover. A new sign-in is required.
            state = SessionState::default();
            guard.replace(state.clone())?;
        }
    }

    if state.session.is_none() && state.phase == Phase::Empty {
        let bootstrap = Bootstrap::new()?;
        let private = secrets(&bootstrap)?;
        state.bootstrap = Some(bootstrap);
        state.phase = Phase::Preparing;
        guard.replace(state.clone())?;
        let flow = match connector.start_authentication_with_purpose(
            &identity.canonical_name,
            &private,
            contributor.then_some("contributor"),
        ) {
            Ok(flow) => flow,
            Err(error) => {
                persist_restart(&mut guard, state)?;
                return Err(one_time_error(error, Some(&identity.canonical_name)));
            }
        };
        let expires_at = handoff_expiry(&flow.expires_at)?;
        let bootstrap = state.bootstrap.as_mut().expect("prepared bootstrap");
        bootstrap.flow_id = Some(flow.flow_id);
        bootstrap.browser_url = Some(flow.browser_url);
        bootstrap.expires_at = Some(expires_at);
        state.phase = Phase::Waiting;
        guard.replace(state.clone())?;
        return Err(pending(state.bootstrap.as_ref().expect("saved bootstrap")));
    }

    if state.session.is_none() && state.phase == Phase::Waiting {
        let bootstrap = state.bootstrap.as_ref().expect("validated waiting state");
        if bootstrap.expires_at.is_none_or(|expiry| expiry <= now()) {
            persist_restart(&mut guard, state)?;
            return Err(diagnostic(
                CloudAuthStatus::Expired,
                "The pending browser sign-in expired.",
                RESTART,
            ));
        }
        let private = secrets(bootstrap)?;
        let flow_id = bootstrap
            .flow_id
            .as_deref()
            .expect("validated flow")
            .to_owned();
        let status = connector
            .authentication_status(&flow_id, &private)
            .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
        // The published connector returns only the validated flow status. The
        // saved flow is bound to this origin/repository/checkout; an authorized
        // repository read below remains the independent readiness requirement.
        match status.as_str() {
            "pending" => return Err(pending(bootstrap)),
            "ready" => {}
            "consumed" | "complete" => {
                persist_restart(&mut guard, state)?;
                return Err(restart_required());
            }
            _ => return Err(restart_required()),
        }
        state.phase = Phase::ExchangingBootstrap;
        guard.replace(state.clone())?;
        let exchange = match connector.exchange_authentication_code(&flow_id, &private) {
            Ok(exchange) => exchange,
            Err(error) => {
                persist_restart(&mut guard, state)?;
                return Err(one_time_error(error, Some(&identity.canonical_name)));
            }
        };
        state.bootstrap.as_mut().expect("exchange bootstrap").code = Some(exchange);
        state.phase = Phase::HaveCode;
        guard.replace(state.clone())?;
    }

    if state.session.is_none() && state.phase == Phase::HaveCode {
        let bootstrap = state.bootstrap.as_ref().expect("validated code state");
        if bootstrap.expires_at.is_none_or(|expiry| expiry <= now()) {
            persist_restart(&mut guard, state)?;
            return Err(diagnostic(
                CloudAuthStatus::Expired,
                "The pending sign-in expired before session exchange.",
                RESTART,
            ));
        }
        let private = secrets(bootstrap)?;
        let code = bootstrap
            .code
            .as_deref()
            .expect("validated saved code")
            .to_owned();
        state.phase = Phase::ExchangingSession;
        guard.replace(state.clone())?;
        let session = match connector.exchange_session(&code, &private) {
            Ok(session) => session,
            Err(error) => {
                persist_restart(&mut guard, state)?;
                return Err(one_time_error(error, Some(&identity.canonical_name)));
            }
        };
        state.session = Some(managed_session(session)?);
        state.bootstrap.as_mut().expect("session bootstrap").code = None;
        state.phase = Phase::CheckingReadiness;
        guard.replace(state.clone())?;
        freshly_exchanged = true;
    }

    let session = state.session.as_ref().ok_or_else(restart_required)?;
    if state.phase == Phase::CheckingReadiness {
        let bootstrap = state
            .bootstrap
            .as_ref()
            .expect("validated completion state");
        let private = secrets(bootstrap)?;
        match connector.complete_authentication(
            bootstrap
                .flow_id
                .as_deref()
                .expect("validated completion flow"),
            &private,
            &session.access_token,
        ) {
            Ok(()) => (),
            Err(error) => {
                if error.adapter_code() == Some("outcome_unknown")
                    || matches!(
                        error.adapter_kind(),
                        Some(
                            memoria_core::data_handler::AdapterErrorKind::Transport
                                | memoria_core::data_handler::AdapterErrorKind::Timeout
                                | memoria_core::data_handler::AdapterErrorKind::Unavailable
                        )
                    )
                {
                    // Account completion is idempotent for the saved session.
                    // Its lost acknowledgement must not ask the human to
                    // repeat the one-time bootstrap or token exchanges.
                    return Err(diagnostic(
                        CloudAuthStatus::OnboardingPending,
                        "Account confirmation has an uncertain outcome; the issued session remains saved and readiness is unconfirmed.",
                        "Agent: retry `decapod cloud login --format json` every 2 seconds for up to 5 minutes to recheck account completion with the saved session, then resume the original task. Preserve the session if still pending. The user does not need to repeat sign-in or run a CLI command.",
                    ));
                }
                if terminal_session_error(&error) {
                    persist_restart(&mut guard, state)?;
                }
                return Err(transport_error_for_repository(
                    error,
                    Some(&identity.canonical_name),
                ));
            }
        };
        // Completion is service-confirmed and idempotent for this session.
        // Denied/action-required responses retain both the issued credential
        // and pending completion, so a later invocation can recheck safely.
        state.bootstrap = None;
        state.phase = Phase::Ready;
        guard.replace(state.clone())?;
    }
    let session = state.session.as_ref().ok_or_else(restart_required)?;
    if session.expires_at <= now() || state.phase != Phase::Ready {
        return Err(restart_required());
    }
    let _ = store.save_origin_session(session);
    Ok((connector, guard, discover_meta, freshly_exchanged))
}

/// Fast local non-blocking readiness check for `decapod workspace status` on
/// Cloud-backed repositories. Performs zero network I/O and returns `false`
/// when no valid ready repository or machine-wide origin session exists.
#[cfg(feature = "supabase-cloud")]
pub fn local_session_ready_for_workspace(project_root: &Path) -> Result<bool, DecapodError> {
    let Ok(origin) = selected_origin() else {
        return Ok(false);
    };
    let Ok(identity) = crate::core::repo_identity::resolve_repository_identity(project_root) else {
        return Ok(false);
    };
    let Ok(store) = SessionStore::for_project(&origin, &identity.canonical_name, project_root)
    else {
        return Ok(false);
    };
    let current_ts = now();
    if let Ok(state) = store.peek_state()
        && state.phase == Phase::Ready
        && state
            .session
            .as_ref()
            .is_some_and(|s| s.expires_at > current_ts)
    {
        return Ok(true);
    }
    if let Ok(Some(origin_session)) = store.load_origin_session()
        && origin_session.expires_at > current_ts
    {
        return Ok(true);
    }
    Ok(false)
}

#[cfg(not(feature = "supabase-cloud"))]
pub fn local_session_ready_for_workspace(_project_root: &Path) -> Result<bool, DecapodError> {
    Ok(false)
}

/// Attach a DPoP `RequestProofSigner` to human-bearer `AccountOperation`
/// connectors when strict first-party request proof policy is active (`#2499`).
///
/// Uses the container signer broker when configured, then any locally enrolled
/// device key for `scope`, and otherwise generates an ephemeral in-memory
/// Ed25519 key without writing an unenrolled key into `DeviceKeyStore`.
#[cfg(feature = "supabase-cloud")]
fn attach_account_request_proof_signer(
    connector: memoria_core::data_handler::CloudConnector,
    project_root: &Path,
    scope: &str,
) -> Result<memoria_core::data_handler::CloudConnector, DecapodError> {
    let connector = connector.with_device_gateway();
    if !connector.requires_request_proof() {
        return Ok(connector);
    }
    if let Ok(socket) = std::env::var("DECAPOD_CONTAINER_SIGNER_SOCKET") {
        let trimmed = socket.trim();
        if !trimmed.is_empty() {
            let repo = std::env::var("DECAPOD_CONTAINER_SIGNER_REPO")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| scope.to_string());
            let agent_id = std::env::var("DECAPOD_AGENT_ID")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "container".to_string());
            let signer: std::sync::Arc<dyn memoria_core::data_handler::RequestProofSigner> =
                std::sync::Arc::new(crate::core::cloud_dpop::ContainerBrokerDpopSigner::new(
                    std::path::PathBuf::from(trimmed),
                    repo,
                    agent_id,
                ));
            return Ok(connector.with_proof_signer(signer));
        }
    }
    let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
        connector.origin(),
        scope,
        project_root,
    )?;
    let key = match key_store.load()? {
        Some(existing) => existing,
        None => crate::core::cloud_dpop::DeviceKeyMaterial::generate(
            crate::core::cloud_dpop::DeviceKeyStorageBackend::PrivateFile0600,
        )?,
    };
    let signer: std::sync::Arc<dyn memoria_core::data_handler::RequestProofSigner> =
        std::sync::Arc::new(crate::core::cloud_dpop::DeviceDpopSigner::new(key));
    Ok(connector.with_proof_signer(signer))
}

#[cfg(feature = "supabase-cloud")]
fn attach_account_request_proof_signer_for_guard(
    connector: memoria_core::data_handler::CloudConnector,
    project_root: &Path,
    guard: &SessionGuard,
    identity: &RepositoryIdentity,
) -> Result<memoria_core::data_handler::CloudConnector, DecapodError> {
    let scope = guard
        .device_session_repository()
        .ok()
        .flatten()
        .unwrap_or_else(|| identity.canonical_name.clone());
    attach_account_request_proof_signer(connector, project_root, &scope)
}

#[cfg(feature = "supabase-cloud")]
pub(crate) fn with_admin_session<T, F>(
    project_root: &Path,
    identity: &RepositoryIdentity,
    f: F,
) -> Result<T, DecapodError>
where
    F: FnOnce(
        &memoria_core::data_handler::CloudConnector,
        &SessionGuard,
        &str,
        Vec<crate::core::propodus::CloudMetadataWarning>,
    ) -> Result<T, DecapodError>,
{
    let (connector, mut guard, discover_meta) =
        acquire_with_metadata(project_root, identity, false)?;
    let connector =
        attach_account_request_proof_signer_for_guard(connector, project_root, &guard, identity)?;
    let bearer = guard
        .state()
        .session
        .as_ref()
        .ok_or_else(restart_required)?
        .access_token
        .clone();
    let initial_warnings = crate::core::propodus::warnings_from_cloud_metadata(&discover_meta);
    let result = f(&connector, &guard, &bearer, initial_warnings);
    account_result(&mut guard, result)
}

#[cfg(feature = "supabase-cloud")]
pub fn connect(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
    check_readiness: bool,
) -> Result<StorageContext, DecapodError> {
    connect_for_journey(
        project_root,
        identity,
        restart,
        check_readiness,
        uses_contributor_admission(project_root),
    )
}

#[cfg(feature = "supabase-cloud")]
pub(crate) fn connect_for_setup(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
) -> Result<StorageContext, DecapodError> {
    connect_for_journey(project_root, identity, restart, true, false)
}

#[cfg(feature = "supabase-cloud")]
fn refresh_human_session_for_mfa_step_up(
    connector: &memoria_core::data_handler::CloudConnector,
    project_root: &Path,
    guard: &mut SessionGuard,
    identity: &RepositoryIdentity,
    current_session: &Session,
) -> Result<Option<Session>, DecapodError> {
    let store =
        SessionStore::for_project(connector.origin(), &identity.canonical_name, project_root)?;
    // If another invocation on this machine already upgraded the origin session to AAL2,
    // adopt it before spending the one-time refresh token.
    if let Ok(Some(origin_session)) = store.load_origin_session()
        && origin_session.expires_at > now().saturating_add(REFRESH_LEAD_SECONDS)
        && bearer_aal2_claim(&origin_session.access_token) == Some(true)
    {
        let mut state = guard.state().clone();
        state.session = Some(origin_session.clone());
        state.phase = Phase::Ready;
        guard.replace(state)?;
        return Ok(Some(origin_session));
    }

    let Some(refresh) = current_session.refresh_token.as_deref() else {
        return Ok(None);
    };
    if crate::core::cloud_dpop::is_dpop_refresh_token(refresh) {
        return Ok(None);
    }

    let mut state = guard.state().clone();
    let following_phase = state.phase;
    state.phase = Phase::Refreshing;
    guard.replace(state.clone())?;

    let mut preserve_session_on_transient = false;
    let refreshed = connector
        .refresh_session(refresh)
        .map_err(|error| {
            preserve_session_on_transient = is_transient_unconsumed_auth_error(&error);
            one_time_error(error, Some(&identity.canonical_name))
        })
        .and_then(managed_session);

    match refreshed {
        Ok(session) => {
            state.session = Some(session.clone());
            state.phase = following_phase;
            guard.replace(state)?;
            let _ = store.save_origin_session(&session);
            Ok(Some(session))
        }
        Err(error) => {
            if preserve_session_on_transient {
                state.phase = following_phase;
                guard.replace(state)?;
            } else {
                persist_restart(guard, state)?;
            }
            Err(error)
        }
    }
}

#[cfg(feature = "supabase-cloud")]
fn resolve_operational_session_with_mfa_refresh(
    connector: &memoria_core::data_handler::CloudConnector,
    guard: &mut SessionGuard,
    project_root: &Path,
    identity: &RepositoryIdentity,
    human_session: &Session,
    routed: &RepositoryIdentity,
    freshly_exchanged: bool,
) -> Result<(memoria_core::data_handler::CloudConnector, Session, Session), DecapodError> {
    match resolve_operational_session(connector, guard, project_root, human_session, routed) {
        Ok((active_connector, active_session)) => {
            Ok((active_connector, active_session, human_session.clone()))
        }
        Err(DecapodError::CloudAuth(diag)) if diag.status == CloudAuthStatus::MfaRequired => {
            if !freshly_exchanged
                && bearer_aal2_claim(&human_session.access_token) == Some(false)
                && let Some(refreshed) = refresh_human_session_for_mfa_step_up(
                    connector,
                    project_root,
                    guard,
                    identity,
                    human_session,
                )?
            {
                let (active_connector, active_session) =
                    resolve_operational_session(connector, guard, project_root, &refreshed, routed)
                        .map_err(|err| match err {
                            DecapodError::CloudAuth(d) => DecapodError::CloudAuth(d.sanitized()),
                            other => other,
                        })?;
                return Ok((active_connector, active_session, refreshed));
            }
            Err(DecapodError::CloudAuth(diag.sanitized()))
        }
        Err(other) => Err(other),
    }
}

#[cfg(feature = "supabase-cloud")]
fn connect_for_journey(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
    check_readiness: bool,
    contributor: bool,
) -> Result<StorageContext, DecapodError> {
    let (connector, mut guard, _, freshly_exchanged) =
        acquire_for_journey(project_root, identity, restart, contributor)?;
    let state = guard.state().clone();
    let human_session = state.session.as_ref().ok_or_else(restart_required)?.clone();
    let control_connector = attach_account_request_proof_signer_for_guard(
        connector.clone(),
        project_root,
        &guard,
        identity,
    )?;
    let result = route_project(
        &control_connector,
        &guard,
        &human_session.access_token,
        identity,
        contributor,
    );
    let routed = account_result(&mut guard, result)?;
    let (_active_connector, active_session, effective_human_session) =
        resolve_operational_session_with_mfa_refresh(
            &connector,
            &mut guard,
            project_root,
            identity,
            &human_session,
            &routed,
            freshly_exchanged,
        )?;
    let used_device_sidecar = active_session.access_token != effective_human_session.access_token;
    let state = guard.state().clone();
    let context = context(connector.origin(), &routed, &active_session)?;
    if check_readiness {
        // A valid cached token is not evidence of current account access.
        // This uses the service's existing authorized task-read contract,
        // which checks grants/entitlement before executing the read. There is
        // no generic SELECT 1 or health-check authorization shortcut.
        if let Err(error) = crate::core::dactyl_todo::DactylTodoStore::new(
            context.clone(),
            routed.canonical_name.clone(),
        )
        .check_read_access()
        {
            return Err(match error {
                DecapodError::DactylError(error) => {
                    if terminal_session_error(&error) {
                        if used_device_sidecar {
                            guard.clear_device_session()?;
                        } else {
                            persist_restart(&mut guard, state)?;
                        }
                    }
                    transport_error_for_read(error, Some(&routed.canonical_name))
                }
                error @ DecapodError::CloudAuth(_) => error,
                _ => diagnostic(
                    CloudAuthStatus::ProviderUnavailable,
                    "The service did not confirm repository read access.",
                    "Retry after the account or service issue is resolved.",
                ),
            });
        }
    }
    Ok(context)
}

#[cfg(feature = "supabase-cloud")]
fn route_project(
    connector: &memoria_core::data_handler::CloudConnector,
    guard: &SessionGuard,
    bearer: &str,
    identity: &RepositoryIdentity,
    contributor: bool,
) -> Result<RepositoryIdentity, DecapodError> {
    if contributor {
        crate::core::cloud_project::contributor_route(connector, bearer, identity)
    } else {
        crate::core::cloud_project::route(connector, guard, bearer, identity)
    }
}

/// Account/project administration stays reachable before data eligibility.
#[cfg(feature = "supabase-cloud")]
pub fn projects(
    project_root: &Path,
    identity: &RepositoryIdentity,
    operation: crate::core::cloud_project::Operation,
) -> Result<crate::core::cloud_project::ProjectOutput, DecapodError> {
    let (connector, mut guard) = acquire(project_root, identity, false)?;
    let connector =
        attach_account_request_proof_signer_for_guard(connector, project_root, &guard, identity)?;
    let bearer = guard
        .state()
        .session
        .as_ref()
        .ok_or_else(restart_required)?
        .access_token
        .clone();
    let result = crate::core::cloud_project::execute(
        &connector,
        &mut guard,
        &bearer,
        operation,
        Some(&identity.canonical_name),
    );
    account_result(&mut guard, result)
}

#[cfg(feature = "supabase-cloud")]
fn account_result<T>(
    guard: &mut SessionGuard,
    result: Result<T, DecapodError>,
) -> Result<T, DecapodError> {
    if let Err(DecapodError::CloudAuth(diagnostic)) = &result
        && matches!(
            diagnostic.status,
            CloudAuthStatus::AuthRequired | CloudAuthStatus::Revoked
        )
    {
        let state = guard.state().clone();
        persist_restart(guard, state)?;
    }
    result
}

#[cfg(not(feature = "supabase-cloud"))]
pub fn connect(
    _project_root: &Path,
    _identity: &RepositoryIdentity,
    _restart: bool,
    _check_readiness: bool,
) -> Result<StorageContext, DecapodError> {
    selected_origin()?;
    unreachable!("disabled cloud returns an error")
}

#[cfg(not(feature = "supabase-cloud"))]
pub(crate) fn connect_for_setup(
    project_root: &Path,
    identity: &RepositoryIdentity,
    restart: bool,
) -> Result<StorageContext, DecapodError> {
    connect(project_root, identity, restart, true)
}

/// Inspect private state without sending a credential or claiming live access.
pub fn status(
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    let origin = selected_origin()?;
    let store = SessionStore::for_project(&origin, &identity.canonical_name, project_root)?;
    let guard = store.lock(LOCK_TIMEOUT)?;
    let routed_repo = guard.device_session_repository().ok().flatten();
    Ok(local_status(
        project_root,
        identity,
        routed_repo.as_deref(),
        &origin,
        guard.state(),
    ))
}

fn load_device_key_for_repo_or_routed(
    origin: &str,
    identity: &RepositoryIdentity,
    routed_repo: Option<&str>,
    project_root: &Path,
) -> Option<crate::core::cloud_dpop::DeviceKeyMaterial> {
    // When an explicit routed project scope is known (from live routing or the
    // checkout's verified `device_session.json`), look up ONLY that exact scope
    // so two distinct UUID-routed projects can never share or fall back across
    // device signing keys (#2037).
    let target_scope = routed_repo
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or(identity.canonical_name.as_str());
    crate::core::cloud_dpop::DeviceKeyStore::for_project(origin, target_scope, project_root)
        .ok()
        .and_then(|ks| ks.load().ok().flatten())
}

fn local_status(
    project_root: &Path,
    identity: &RepositoryIdentity,
    routed_repo: Option<&str>,
    origin: &str,
    state: &SessionState,
) -> serde_json::Value {
    let device_key =
        load_device_key_for_repo_or_routed(origin, identity, routed_repo, project_root);
    serde_json::json!({
        "schema_version": "decapod.cloud.session.v1",
        "repository": identity.canonical_name,
        "first_party_origin_staged": origin == FIRST_PARTY_CLOUD_ORIGIN,
        "phase": state.phase,
        "credential_present": state.session.is_some(),
        "expires_at": state.session.as_ref().map(|session| session.expires_at),
        "device_key_present": device_key.is_some(),
        "device_jkt": device_key.as_ref().map(|k| k.jkt.clone()),
        "device_keystore": device_key.as_ref().map(|k| k.backend.as_str()),
        "server_readiness": "not_checked",
    })
}

#[cfg(feature = "supabase-cloud")]
fn knowledge_ref_name(raw: &str) -> Result<String, DecapodError> {
    use memoria_core::{
        git_object_store::normalize_git_ref_name, storage_backend::validate_storage_ref_name,
    };
    let invalid = || DecapodError::ValidationError("Invalid knowledge ref".into());
    let name = normalize_git_ref_name(raw).map_err(|_| invalid())?;
    validate_storage_ref_name(&name).map_err(|_| invalid())?;
    // Never silently trim the requested name. Git also reserves dot-prefixed
    // components and lock-file suffixes even within a valid storage key.
    if raw.trim() != raw
        || name
            .split('/')
            .any(|part| part.starts_with('.') || part.ends_with(".lock"))
    {
        return Err(invalid());
    }
    Ok(name)
}

#[cfg(feature = "supabase-cloud")]
fn exact_knowledge_ref(
    project: &str,
    name: &str,
    rows: &[memoria_core::storage_backend::RefState],
) -> Result<serde_json::Value, DecapodError> {
    use memoria_core::git_object_store::validate_git_oid;
    let row = match rows {
        [] => {
            return Err(DecapodError::ValidationError(
                "Remote knowledge ref is absent".into(),
            ));
        }
        [row]
            if row.ref_name == name
                && row.generation > 0
                && validate_git_oid(&row.target_oid).is_ok()
                && row.target_oid.bytes().any(|b| b != b'0') =>
        {
            row
        }
        _ => {
            return Err(DecapodError::ValidationError(
                "Remote knowledge ref response is inconsistent".into(),
            ));
        }
    };
    Ok(serde_json::json!({
        "project": project,
        "ref": name,
        "oid": row.target_oid,
        "generation": row.generation,
    }))
}

/// Query the managed remote without interactive sign-in or local ref fallback.
#[cfg(feature = "supabase-cloud")]
pub fn knowledge_ref(
    project_root: &Path,
    identity: &RepositoryIdentity,
    reference: &str,
) -> Result<serde_json::Value, DecapodError> {
    use memoria_core::{
        dactyl_transport::DactylCloudTransport,
        storage_backend::{CloudObjectStoreBackend, MemoriaStorageBackend, ReadLookupRequest},
    };
    let name = knowledge_ref_name(reference)?;
    // Account routing and operational reads can require different sessions.
    // Resolve both through the existing managed, noninteractive read path.
    let (connector, context) = connect_existing_read_only(project_root, identity)?;
    context.validate()?;
    let selected = context.route().repository_identity().ok_or_else(|| {
        DecapodError::ValidationError("Remote repository identity is required".into())
    })?;
    let bearer = context.bearer().ok_or_else(restart_required)?;
    let unavailable = |_| {
        diagnostic(
            CloudAuthStatus::ProviderUnavailable,
            "The authorized knowledge ref could not be verified.",
            "Check repository access and the current session before retrying.",
        )
    };
    let transport = DactylCloudTransport::new(connector, &selected.canonical_name)
        .map_err(unavailable)?
        .with_bearer_token(bearer);
    let response = CloudObjectStoreBackend::new(transport)
        .read_batch(&ReadLookupRequest {
            ref_names: vec![name.clone()],
            ..Default::default()
        })
        .map_err(unavailable)?;
    exact_knowledge_ref(&selected.canonical_name, &name, &response.refs)
}

#[cfg(not(feature = "supabase-cloud"))]
pub fn knowledge_ref(
    _root: &Path,
    _identity: &RepositoryIdentity,
    _reference: &str,
) -> Result<serde_json::Value, DecapodError> {
    Err(DecapodError::ValidationError(
        "Knowledge ref lookup requires supabase-cloud".into(),
    ))
}

#[cfg(feature = "supabase-cloud")]
pub fn status_live(
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    use memoria_core::data_handler::{AccountOperation, CloudConnector, CloudResponseMetadata};

    let origin = selected_origin()?;
    let store = SessionStore::for_project(&origin, &identity.canonical_name, project_root)?;
    let guard = store.lock(LOCK_TIMEOUT)?;
    let state = guard.state();
    let session = state
        .session
        .as_ref()
        .filter(|session| {
            matches!(state.phase, Phase::Ready | Phase::CheckingReadiness)
                && session.expires_at > now()
        })
        .ok_or_else(|| {
            diagnostic(
                CloudAuthStatus::AuthRequired,
                "Live cloud status requires a current managed session.",
                "Run `decapod cloud login` to establish a session, then repeat live status.",
            )
        })?;
    let (connector, discover_meta) = CloudConnector::discover_with_metadata(&origin)
        .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
    let connector = attach_account_request_proof_signer_for_guard(
        attach_read_retry_budget(connector),
        project_root,
        &guard,
        identity,
    )?;
    let mut warnings = crate::core::propodus::warnings_from_cloud_metadata(&discover_meta);
    let selected =
        crate::core::cloud_project::route(&connector, &guard, &session.access_token, identity)?;
    let mut req_meta = CloudResponseMetadata::default();
    let response = connector
        .account_request_with_metadata(
            AccountOperation::Status,
            &serde_json::json!({
                "version": 1,
                "project_id": selected.canonical_name,
                "operation": "resource_limits",
            }),
            &session.access_token,
            None,
            None,
            &mut req_meta,
        )
        .map_err(|error| {
            transport_error_for_operation_with_metadata(
                &error,
                Some(&selected.canonical_name),
                memoria_core::data_handler::OperationKind::Read,
                Some(&req_meta),
            )
        })?;
    warnings.extend(crate::core::propodus::warnings_from_cloud_metadata(
        &req_meta,
    ));
    if response["version"] != 1 {
        return Err(diagnostic(
            CloudAuthStatus::ProviderUnavailable,
            "The service did not return a resource-limit summary.",
            "Check the selected project's usage and spend cap in Darkmatter Settings.",
        ));
    }
    let (resources, spend_cap_status, spend_cap_warning) =
        crate::core::cloud_admin::parse_resource_limits_response(&response).map_err(|_| {
            diagnostic(
                CloudAuthStatus::ProviderUnavailable,
                "The service did not return a resource-limit summary.",
                "Check the selected project's usage and spend cap in Darkmatter Settings.",
            )
        })?;
    let mut result = local_status(
        project_root,
        identity,
        Some(selected.canonical_name.as_str()),
        &origin,
        state,
    );
    result["resource_limits"] = resources;
    if let Some(spend_status) = spend_cap_status {
        result["spend_cap_status"] = serde_json::json!(spend_status);
        result["spend_cap_warning"] = serde_json::json!(spend_cap_warning);
    }
    if !warnings.is_empty() {
        result["warnings"] = serde_json::json!(warnings);
    }
    Ok(result)
}

#[cfg(not(feature = "supabase-cloud"))]
pub fn status_live(
    _project_root: &Path,
    _identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    selected_origin()?;
    unreachable!("cloud origin is unavailable without the supabase-cloud feature")
}

pub fn devices(
    project_root: &Path,
    identity: &RepositoryIdentity,
    live: bool,
) -> Result<serde_json::Value, DecapodError> {
    let origin = selected_origin()?;
    let store = SessionStore::for_project(&origin, &identity.canonical_name, project_root)?;
    let guard = store.lock(LOCK_TIMEOUT)?;
    let state = guard.state();
    let cached_routed = guard.device_session_repository().ok().flatten();
    let mut devices_list = Vec::new();
    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut server_readiness = "not_checked";
    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut warnings: Vec<crate::core::propodus::CloudMetadataWarning> = Vec::new();
    #[cfg(feature = "supabase-cloud")]
    let target_scope = if live {
        use memoria_core::data_handler::{AccountOperation, CloudConnector, CloudResponseMetadata};

        let session = state
            .session
            .as_ref()
            .filter(|session| {
                matches!(state.phase, Phase::Ready | Phase::CheckingReadiness)
                    && session.expires_at > now()
            })
            .ok_or_else(|| {
                diagnostic(
                    CloudAuthStatus::AuthRequired,
                    "Live cloud device inspection requires a current managed session.",
                    "Run `decapod cloud login` to establish a session, then repeat `decapod cloud devices --live`.",
                )
            })?;
        let (connector, discover_meta) = CloudConnector::discover_with_metadata(&origin)
            .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
        let connector = attach_account_request_proof_signer_for_guard(
            attach_read_retry_budget(connector),
            project_root,
            &guard,
            identity,
        )?;
        warnings.extend(crate::core::propodus::warnings_from_cloud_metadata(
            &discover_meta,
        ));
        let selected =
            crate::core::cloud_project::route(&connector, &guard, &session.access_token, identity)?;
        let mut req_meta = CloudResponseMetadata::default();
        let response = connector
            .account_request_with_metadata(
                AccountOperation::Status,
                &serde_json::json!({
                    "version": 1,
                    "project_id": selected.canonical_name,
                }),
                &session.access_token,
                None,
                None,
                &mut req_meta,
            )
            .map_err(|error| {
                transport_error_for_operation_with_metadata(
                    &error,
                    Some(&selected.canonical_name),
                    memoria_core::data_handler::OperationKind::Read,
                    Some(&req_meta),
                )
            })?;
        warnings.extend(crate::core::propodus::warnings_from_cloud_metadata(
            &req_meta,
        ));
        if response.get("backend_authorized").and_then(|v| v.as_bool()) == Some(true) {
            server_readiness = "checked";
        }
        selected.canonical_name
    } else {
        cached_routed.unwrap_or_else(|| identity.canonical_name.clone())
    };
    #[cfg(not(feature = "supabase-cloud"))]
    let target_scope = {
        if live {
            let _ = state;
            unreachable!("cloud origin is unavailable without the supabase-cloud feature");
        }
        cached_routed.unwrap_or_else(|| identity.canonical_name.clone())
    };
    let key_store =
        crate::core::cloud_dpop::DeviceKeyStore::for_project(&origin, &target_scope, project_root)?;
    if let Some(entry) = key_store.inspect(&origin, &target_scope)? {
        devices_list.push(serde_json::json!(entry));
    }
    Ok(serde_json::json!({
        "schema_version": "decapod.cloud.devices.v1",
        "repository": identity.canonical_name,
        "phase": state.phase,
        "credential_present": state.session.is_some(),
        "keystore_policy": crate::core::cloud_dpop::keystore_policy_label(),
        "os_keychain_available": crate::core::cloud_dpop::os_keychain_available(),
        "server_readiness": server_readiness,
        "devices": devices_list,
        "warnings": warnings,
    }))
}

pub fn logout(
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    let origin = selected_origin()?;
    let store = SessionStore::for_project(&origin, &identity.canonical_name, project_root)?;
    let mut guard = store.lock(LOCK_TIMEOUT)?;
    let had_session = guard.state().session.is_some();
    guard.clear_for_restart()?;
    let queues_purged =
        crate::core::cloud_observation::purge_pending_cloud_disk_queues(project_root)?;
    Ok(serde_json::json!({
        "schema_version": "decapod.cloud.logout.v1",
        "repository": identity.canonical_name,
        "session_cleared": had_session,
        "queues_purged": queues_purged,
        "status": "logged_out",
    }))
}

#[cfg(feature = "supabase-cloud")]
enum DpopStepError {
    Dactyl(memoria_core::data_handler::DactylError),
    Decapod(DecapodError),
}

#[cfg(feature = "supabase-cloud")]
fn default_device_label() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "decapod-cli".to_string())
}

#[cfg(feature = "supabase-cloud")]
fn parse_device_session_response(response: &serde_json::Value) -> Result<Session, DecapodError> {
    let access_token = response
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|t| crate::core::cloud_dpop::is_dpop_access_token(t))
        .ok_or_else(|| {
            diagnostic(
                CloudAuthStatus::ProviderUnavailable,
                "The service returned an invalid or missing DPoP device access token.",
                "Retry the command after verifying the device session endpoint.",
            )
        })?
        .to_owned();
    let refresh_token = match response.get("refresh_token").and_then(|v| v.as_str()) {
        Some(rt) => {
            if !crate::core::cloud_dpop::is_dpop_refresh_token(rt) {
                return Err(diagnostic(
                    CloudAuthStatus::ProviderUnavailable,
                    "The service returned an invalid DPoP device refresh token.",
                    "Retry the command after verifying the device session endpoint.",
                ));
            }
            Some(rt.to_owned())
        }
        None => None,
    };
    let current = now();
    let expires_at = if let Some(ts) = response.get("expires_at_unix").and_then(|v| v.as_i64()) {
        ts
    } else if let Some(ts) = response.get("expires_at").and_then(|v| v.as_i64()) {
        ts
    } else if let Some(ts_str) = response.get("expires_at").and_then(|v| v.as_str()) {
        crate::core::time::parse_rfc3339(ts_str)
            .map_err(|_| {
                diagnostic(
                    CloudAuthStatus::ProviderUnavailable,
                    "The service returned an invalid device session expiry timestamp.",
                    RESTART,
                )
            })?
            .unix_timestamp()
    } else {
        let expires_in = response
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(900);
        if !(1..=86_400).contains(&expires_in) {
            return Err(diagnostic(
                CloudAuthStatus::ProviderUnavailable,
                "The service returned an invalid device session lifetime.",
                RESTART,
            ));
        }
        current.saturating_add(expires_in)
    };
    if expires_at <= current {
        return Err(diagnostic(
            CloudAuthStatus::Expired,
            "The service returned an already-expired device session.",
            RESTART,
        ));
    }
    Ok(Session {
        access_token,
        refresh_token,
        expires_at,
    })
}

#[cfg(feature = "supabase-cloud")]
fn enroll_device_raw(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    project_root: &Path,
    identity: &RepositoryIdentity,
    label: &str,
) -> Result<serde_json::Value, DpopStepError> {
    let challenge_connector = attach_account_request_proof_signer(
        connector.clone(),
        project_root,
        &identity.canonical_name,
    )
    .map_err(DpopStepError::Decapod)?;
    let challenge = challenge_connector
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceChallenge,
            &serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
            }),
            bearer,
            None,
        )
        .map_err(DpopStepError::Dactyl)?;
    let nonce = challenge
        .get("nonce")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            DpopStepError::Decapod(diagnostic(
                CloudAuthStatus::ProviderUnavailable,
                "Device enrollment challenge response omitted required nonce.",
                "Retry device enrollment after the service is healthy.",
            ))
        })?;
    let audience = challenge
        .get("audience")
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| connector.origin());
    let challenge_id = challenge.get("challenge_id").and_then(|v| v.as_str());

    let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
        connector.origin(),
        &identity.canonical_name,
        project_root,
    )
    .map_err(DpopStepError::Decapod)?;
    let existing_key = key_store.load().map_err(DpopStepError::Decapod)?;
    let should_persist_key = existing_key.is_none();
    let key = std::sync::Arc::new(match existing_key {
        Some(existing) => existing,
        None => crate::core::cloud_dpop::DeviceKeyMaterial::generate(
            crate::core::cloud_dpop::DeviceKeyStorageBackend::PrivateFile0600,
        )
        .map_err(DpopStepError::Decapod)?,
    });
    let signer = std::sync::Arc::new(
        crate::core::cloud_dpop::scoped_device_dpop_signer(
            std::sync::Arc::clone(&key),
            connector.origin(),
            &identity.canonical_name,
            bearer,
            Some(audience),
        )
        .map_err(DpopStepError::Decapod)?,
    );
    memoria_core::data_handler::RequestProofSigner::observe_nonce(signer.as_ref(), "", nonce);

    let mut enroll_body = serde_json::json!({
        "version": 1,
        "nonce": nonce,
        "label": label,
    });
    if let Some(cid) = challenge_id {
        enroll_body["challenge_id"] = serde_json::json!(cid);
    } else {
        enroll_body["project_id"] = serde_json::json!(identity.canonical_name);
    }
    let response = connector
        .clone()
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(signer)
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceEnroll,
            &enroll_body,
            bearer,
            None,
        )
        .map_err(DpopStepError::Dactyl)?;
    if should_persist_key {
        key_store
            .save(key.as_ref())
            .map_err(DpopStepError::Decapod)?;
    }
    if let Some(device_key_id) = response
        .get("device_key_id")
        .or_else(|| response.pointer("/device_key/id"))
        .and_then(|v| v.as_str())
    {
        let _ = key_store.record_device_key_id(&key.jkt, device_key_id);
    }
    Ok(response)
}

#[cfg(feature = "supabase-cloud")]
fn exchange_device_session_raw(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    key: std::sync::Arc<crate::core::cloud_dpop::DeviceKeyMaterial>,
    identity: &RepositoryIdentity,
) -> Result<(Session, Option<String>), DpopStepError> {
    let signer = std::sync::Arc::new(
        crate::core::cloud_dpop::scoped_device_dpop_signer(
            key,
            connector.origin(),
            &identity.canonical_name,
            bearer,
            None,
        )
        .map_err(DpopStepError::Decapod)?,
    );
    let response = connector
        .clone()
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(signer)
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceSession,
            &serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
            }),
            bearer,
            None,
        )
        .map_err(DpopStepError::Dactyl)?;
    let session = parse_device_session_response(&response).map_err(DpopStepError::Decapod)?;
    let device_key_id = response
        .get("device_key_id")
        .or_else(|| response.pointer("/device_key/id"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    Ok((session, device_key_id))
}

#[cfg(feature = "supabase-cloud")]
fn refresh_device_session_with_connector(
    connector: &memoria_core::data_handler::CloudConnector,
    project_root: &Path,
    identity: &RepositoryIdentity,
    current_access_token: &str,
    refresh_token: &str,
) -> Result<Session, DpopStepError> {
    let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
        connector.origin(),
        &identity.canonical_name,
        project_root,
    )
    .map_err(DpopStepError::Decapod)?;
    let key = key_store
        .load()
        .map_err(DpopStepError::Decapod)?
        .ok_or_else(|| {
            DpopStepError::Decapod(diagnostic(
                CloudAuthStatus::KeyLost,
                "Refreshing a DPoP device session requires the enrolled local device key.",
                "Run `decapod cloud revoke --local-only`, then `decapod cloud login --restart`.",
            ))
        })?;
    let signer = std::sync::Arc::new(
        crate::core::cloud_dpop::scoped_device_dpop_signer(
            std::sync::Arc::new(key),
            connector.origin(),
            &identity.canonical_name,
            current_access_token,
            None,
        )
        .map_err(DpopStepError::Decapod)?,
    );
    let response = connector
        .clone()
        .with_device_gateway()
        .with_strict_request_proof()
        .with_proof_signer(signer)
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceRefresh,
            &serde_json::json!({
                "version": 1,
                "refresh_token": refresh_token,
                "project_id": identity.canonical_name,
            }),
            current_access_token,
            None,
        )
        .map_err(DpopStepError::Dactyl)?;
    parse_device_session_response(&response).map_err(DpopStepError::Decapod)
}

#[cfg(feature = "supabase-cloud")]
fn resolve_operational_session(
    connector: &memoria_core::data_handler::CloudConnector,
    guard: &mut SessionGuard,
    project_root: &Path,
    human_session: &Session,
    routed: &RepositoryIdentity,
) -> Result<(memoria_core::data_handler::CloudConnector, Session), DecapodError> {
    if std::env::var("DECAPOD_CONTAINER_SIGNER_SOCKET")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
    {
        let active = guard
            .device_session(&routed.canonical_name)?
            .unwrap_or_else(|| human_session.clone());
        let mut active_connector = connector.clone();
        if crate::core::cloud_dpop::is_dpop_access_token(&active.access_token) {
            active_connector = active_connector.with_device_gateway();
        }
        if let Some(signer) = crate::core::cloud_dpop::resolve_request_proof_signer_for_bearer(
            connector.origin(),
            &routed.canonical_name,
            project_root,
            &active.access_token,
            connector.requires_request_proof(),
        )? {
            active_connector = active_connector
                .with_device_gateway()
                .with_strict_request_proof()
                .with_proof_signer(signer);
        }
        return Ok((active_connector, active));
    }
    if crate::core::cloud_dpop::cloud_auth_scheme_override() == Some("bearer")
        && !crate::core::cloud_dpop::is_dpop_access_token(&human_session.access_token)
        && !connector.requires_request_proof()
    {
        return Ok((connector.clone(), human_session.clone()));
    }
    if crate::core::cloud_dpop::is_dpop_access_token(&human_session.access_token) {
        let signer = crate::core::cloud_dpop::resolve_request_proof_signer_for_bearer(
            connector.origin(),
            &routed.canonical_name,
            project_root,
            &human_session.access_token,
            true,
        )?
        .ok_or_else(|| {
            DecapodError::CloudAuth(
                CloudAuthDiagnostic::new(
                    CloudAuthStatus::KeyLost,
                    "Cloud DPoP session requires an enrolled local device key to sign requests.",
                    "Run `decapod cloud revoke --local-only`, then `decapod cloud login --restart`.",
                )
                .with_error_code(CloudAuthErrorCode::DeviceProofRequired),
            )
        })?;
        return Ok((
            connector
                .clone()
                .with_device_gateway()
                .with_strict_request_proof()
                .with_proof_signer(signer),
            human_session.clone(),
        ));
    }

    let strict_dpop = connector.requires_request_proof()
        || crate::core::cloud_dpop::cloud_auth_scheme_override() == Some("dpop");
    let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
        connector.origin(),
        &routed.canonical_name,
        project_root,
    )?;

    if let Some(cached) = guard.device_session(&routed.canonical_name)? {
        if let Some(key) = key_store.load()? {
            if cached.expires_at > now().saturating_add(REFRESH_LEAD_SECONDS) {
                let signer =
                    std::sync::Arc::new(crate::core::cloud_dpop::scoped_device_dpop_signer(
                        std::sync::Arc::new(key),
                        connector.origin(),
                        &routed.canonical_name,
                        &cached.access_token,
                        None,
                    )?);
                return Ok((
                    connector
                        .clone()
                        .with_device_gateway()
                        .with_strict_request_proof()
                        .with_proof_signer(signer),
                    cached,
                ));
            }
            if let Some(rt) = cached
                .refresh_token
                .as_deref()
                .filter(|t| crate::core::cloud_dpop::is_dpop_refresh_token(t))
            {
                match refresh_device_session_with_connector(
                    connector,
                    project_root,
                    routed,
                    &cached.access_token,
                    rt,
                ) {
                    Ok(refreshed) => {
                        guard.replace_device_session(&routed.canonical_name, refreshed.clone())?;
                        let signer = std::sync::Arc::new(
                            crate::core::cloud_dpop::scoped_device_dpop_signer(
                                std::sync::Arc::new(key),
                                connector.origin(),
                                &routed.canonical_name,
                                &refreshed.access_token,
                                None,
                            )?,
                        );
                        return Ok((
                            connector
                                .clone()
                                .with_device_gateway()
                                .with_strict_request_proof()
                                .with_proof_signer(signer),
                            refreshed,
                        ));
                    }
                    Err(DpopStepError::Dactyl(err)) => {
                        if matches!(
                            err.adapter_code(),
                            Some(
                                "refresh_reuse_detected" | "device_revoked" | "device_key_expired"
                            )
                        ) {
                            guard.clear_device_session()?;
                            return Err(transport_error_for_repository(
                                err,
                                Some(&routed.canonical_name),
                            ));
                        }
                        if matches!(
                            err.adapter_code(),
                            Some(
                                "invalid_token"
                                    | "session_expired"
                                    | "session_revoked"
                                    | "session_not_found"
                                    | "invalid_grant"
                                    | "refresh_token_not_found"
                            )
                        ) {
                            guard.clear_device_session()?;
                        } else {
                            return Err(transport_error_for_repository(
                                err,
                                Some(&routed.canonical_name),
                            ));
                        }
                    }
                    Err(DpopStepError::Decapod(err)) => return Err(err),
                }
            } else {
                guard.clear_device_session()?;
            }
        } else {
            guard.clear_device_session()?;
        }
    }

    if let Some(existing_key) = key_store.load()? {
        let existing_key = std::sync::Arc::new(existing_key);
        match exchange_device_session_raw(
            connector,
            &human_session.access_token,
            std::sync::Arc::clone(&existing_key),
            routed,
        ) {
            Ok((dpop_session, key_id)) => {
                if let Some(id) = key_id.as_deref() {
                    let _ = key_store.record_device_key_id(&existing_key.jkt, id);
                }
                guard.replace_device_session(&routed.canonical_name, dpop_session.clone())?;
                let signer =
                    std::sync::Arc::new(crate::core::cloud_dpop::scoped_device_dpop_signer(
                        existing_key,
                        connector.origin(),
                        &routed.canonical_name,
                        &dpop_session.access_token,
                        None,
                    )?);
                return Ok((
                    connector
                        .clone()
                        .with_device_gateway()
                        .with_strict_request_proof()
                        .with_proof_signer(signer),
                    dpop_session,
                ));
            }
            Err(DpopStepError::Dactyl(err)) => {
                let is_unenrolled_device_error = matches!(
                    err.adapter_code(),
                    Some("device_not_enrolled" | "device_key_not_found" | "invalid_dpop_proof")
                );
                if !is_unenrolled_device_error
                    && err.adapter_kind()
                        == Some(memoria_core::data_handler::AdapterErrorKind::NotFound)
                    && !strict_dpop
                {
                    return Ok((connector.clone(), human_session.clone()));
                }
                if !is_unenrolled_device_error {
                    return Err(transport_error_for_repository(
                        err,
                        Some(&routed.canonical_name),
                    ));
                }
            }
            Err(DpopStepError::Decapod(err)) => return Err(err),
        }
    }

    match enroll_device_raw(
        connector,
        &human_session.access_token,
        project_root,
        routed,
        &default_device_label(),
    ) {
        Ok(_) => (),
        Err(DpopStepError::Dactyl(err)) => {
            if err.adapter_kind() == Some(memoria_core::data_handler::AdapterErrorKind::NotFound)
                && !strict_dpop
            {
                return Ok((connector.clone(), human_session.clone()));
            }
            return Err(transport_error_for_repository(
                err,
                Some(&routed.canonical_name),
            ));
        }
        Err(DpopStepError::Decapod(err)) => return Err(err),
    }

    let enrolled_key = std::sync::Arc::new(key_store.load()?.ok_or_else(|| {
        diagnostic(
            CloudAuthStatus::KeyLost,
            "Enrolled local device key could not be loaded after device registration.",
            "Run `decapod cloud revoke --local-only`, then `decapod cloud login --restart`.",
        )
    })?);
    let (dpop_session, key_id) = exchange_device_session_raw(
        connector,
        &human_session.access_token,
        std::sync::Arc::clone(&enrolled_key),
        routed,
    )
    .map_err(|err| match err {
        DpopStepError::Dactyl(error) => {
            transport_error_for_repository(error, Some(&routed.canonical_name))
        }
        DpopStepError::Decapod(error) => error,
    })?;
    if let Some(id) = key_id.as_deref() {
        let _ = key_store.record_device_key_id(&enrolled_key.jkt, id);
    }
    guard.replace_device_session(&routed.canonical_name, dpop_session.clone())?;
    let signer = std::sync::Arc::new(crate::core::cloud_dpop::scoped_device_dpop_signer(
        enrolled_key,
        connector.origin(),
        &routed.canonical_name,
        &dpop_session.access_token,
        None,
    )?);
    Ok((
        connector
            .clone()
            .with_device_gateway()
            .with_strict_request_proof()
            .with_proof_signer(signer),
        dpop_session,
    ))
}

/// Inspect enrolled server-side device keys via `dactyl-db 0.19.0`
/// `AccountOperation::DeviceKeys` (`#133`).
#[cfg(feature = "supabase-cloud")]
pub fn list_device_keys_with_connector(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    connector
        .clone()
        .with_device_gateway()
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceKeys,
            &serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
            }),
            bearer,
            None,
        )
        .map_err(|error| transport_error_for_repository(error, Some(&identity.canonical_name)))
}

/// Inspect active server-side DPoP device sessions via `dactyl-db 0.19.0`
/// `AccountOperation::DeviceSessions` (`#133`).
#[cfg(feature = "supabase-cloud")]
pub fn list_device_sessions_with_connector(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    connector
        .clone()
        .with_device_gateway()
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceSessions,
            &serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
            }),
            bearer,
            None,
        )
        .map_err(|error| transport_error_for_repository(error, Some(&identity.canonical_name)))
}

/// Acquire an authenticated `CloudConnector`, routed repository identity, and
/// current bearer token for control-plane RPC calls (`propodus_repository_access_v1`,
/// `propodus_proof_acceptance_v1`, `propodus_proof_acceptance_get_v1`).
#[cfg(feature = "supabase-cloud")]
pub fn connect_control(
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<
    (
        memoria_core::data_handler::CloudConnector,
        RepositoryIdentity,
        String,
    ),
    DecapodError,
> {
    let contributor = uses_contributor_admission(project_root);
    let (connector, mut guard, _, freshly_exchanged) =
        acquire_for_journey(project_root, identity, false, contributor)?;
    let state = guard.state().clone();
    let human_session = state.session.as_ref().ok_or_else(restart_required)?.clone();
    let control_connector = attach_account_request_proof_signer_for_guard(
        connector.clone(),
        project_root,
        &guard,
        identity,
    )?;
    let result = route_project(
        &control_connector,
        &guard,
        &human_session.access_token,
        identity,
        contributor,
    );
    let routed = account_result(&mut guard, result)?;
    let (active_connector, active_session, _effective_human) =
        resolve_operational_session_with_mfa_refresh(
            &connector,
            &mut guard,
            project_root,
            identity,
            &human_session,
            &routed,
            freshly_exchanged,
        )?;
    Ok((active_connector, routed, active_session.access_token))
}

/// Connect non-interactively to an already-authenticated Cloud session for
/// authoritative read-only security evidence collection (`#2179`).
///
/// Unlike [`connect`] and [`connect_control`], this helper NEVER starts an
/// interactive onboarding flow when no session is saved and NEVER opens or
/// falls back to retained Local SQLite state.
#[cfg(feature = "supabase-cloud")]
pub(crate) fn connect_existing_read_only(
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<(memoria_core::data_handler::CloudConnector, StorageContext), DecapodError> {
    let selected = selected_origin()?;
    let probe_store = SessionStore::for_project(&selected, &identity.canonical_name, project_root)?;
    let has_project_session = probe_store
        .peek_state()
        .ok()
        .is_some_and(|st| st.phase != Phase::RestartRequired && st.session.is_some());
    let has_origin_session = probe_store
        .load_origin_session()
        .ok()
        .flatten()
        .is_some_and(|s| s.expires_at > now().saturating_add(REFRESH_LEAD_SECONDS));
    if !has_project_session && !has_origin_session {
        return Err(diagnostic(
            CloudAuthStatus::Missing,
            "No active Decapod Cloud session is available to read authoritative security evidence.",
            "Sign in to Decapod Cloud (`decapod cloud login`) and rerun validation.",
        ));
    }

    let (connector, _) =
        memoria_core::data_handler::CloudConnector::discover_with_metadata(&selected)
            .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
    let mut connector = attach_read_retry_budget(connector);
    if let Some(signer) = crate::core::cloud_dpop::active_request_proof_signer(
        connector.origin(),
        &identity.canonical_name,
        project_root,
    ) {
        connector = connector.with_proof_signer(signer);
    }
    let store =
        SessionStore::for_project(connector.origin(), &identity.canonical_name, project_root)?;
    let mut guard = store.lock(LOCK_TIMEOUT)?;
    let mut state = guard.state().clone();
    if state.phase == Phase::RestartRequired {
        return Err(restart_required());
    }
    if state.phase == Phase::Empty
        && state.session.is_none()
        && state.bootstrap.is_none()
        && let Ok(Some(reused)) = store.load_origin_session()
        && reused.expires_at > now().saturating_add(REFRESH_LEAD_SECONDS)
    {
        state.session = Some(reused);
        state.phase = Phase::Ready;
        guard.replace(state.clone())?;
    }
    if state
        .session
        .as_ref()
        .is_some_and(|s| s.expires_at <= now().saturating_add(REFRESH_LEAD_SECONDS))
    {
        let refresh = state.session.as_ref().and_then(|s| s.refresh_token.clone());
        if let Some(refresh) = refresh {
            let following_phase = if state.bootstrap.is_some() {
                Phase::CheckingReadiness
            } else {
                Phase::Ready
            };
            state.phase = Phase::Refreshing;
            guard.replace(state.clone())?;
            let current_access_token = state
                .session
                .as_ref()
                .map(|s| s.access_token.clone())
                .unwrap_or_default();
            let mut preserve_session_on_transient = false;
            let refreshed = if crate::core::cloud_dpop::is_dpop_refresh_token(&refresh) {
                refresh_device_session_with_connector(
                    &connector,
                    project_root,
                    identity,
                    &current_access_token,
                    &refresh,
                )
                .map_err(|err| match err {
                    DpopStepError::Dactyl(error) => {
                        preserve_session_on_transient = is_transient_unconsumed_auth_error(&error);
                        one_time_error(error, Some(&identity.canonical_name))
                    }
                    DpopStepError::Decapod(error) => error,
                })
            } else {
                connector
                    .refresh_session(&refresh)
                    .map_err(|error| {
                        preserve_session_on_transient = is_transient_unconsumed_auth_error(&error);
                        one_time_error(error, Some(&identity.canonical_name))
                    })
                    .and_then(managed_session)
            };
            match refreshed {
                Ok(session) => {
                    state.session = Some(session);
                    state.phase = following_phase;
                    guard.replace(state.clone())?;
                }
                Err(error) => {
                    if preserve_session_on_transient {
                        state.phase = following_phase;
                        guard.replace(state)?;
                    } else {
                        persist_restart(&mut guard, state)?;
                    }
                    return Err(error);
                }
            }
        } else {
            return Err(diagnostic(
                CloudAuthStatus::Expired,
                "The saved Decapod Cloud session expired without a refresh credential.",
                RESTART,
            ));
        }
    }
    let human_session = state.session.as_ref().ok_or_else(restart_required)?.clone();
    let contributor = uses_contributor_admission(project_root);
    let control_connector = attach_account_request_proof_signer_for_guard(
        connector.clone(),
        project_root,
        &guard,
        identity,
    )?;
    let result = route_project(
        &control_connector,
        &guard,
        &human_session.access_token,
        identity,
        contributor,
    );
    let routed = account_result(&mut guard, result)?;
    let (active_connector, active_session) = resolve_operational_session(
        &connector,
        &mut guard,
        project_root,
        &human_session,
        &routed,
    )?;
    let storage_context = context(connector.origin(), &routed, &active_session)?;
    Ok((active_connector, storage_context))
}

/// Perform challenge-response Ed25519 device key enrollment via `dactyl-db 0.19.0`
/// `AccountOperation::{DeviceChallenge, DeviceEnroll}` (`#1778`, `#1878`).
#[cfg(feature = "supabase-cloud")]
pub fn enroll_device_with_connector(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    project_root: &Path,
    identity: &RepositoryIdentity,
    label: &str,
) -> Result<serde_json::Value, DecapodError> {
    enroll_device_raw(connector, bearer, project_root, identity, label).map_err(|err| match err {
        DpopStepError::Dactyl(error) => {
            transport_error_for_repository(error, Some(&identity.canonical_name))
        }
        DpopStepError::Decapod(error) => error,
    })
}

/// Request an account-level AAL2 MFA step-up challenge via `dactyl-db 0.19.0`
/// `AccountOperation::DeviceStepUp` (`#1778`).
#[cfg(feature = "supabase-cloud")]
pub fn request_mfa_step_up(
    connector: &memoria_core::data_handler::CloudConnector,
    bearer: &str,
    project_root: &Path,
    identity: &RepositoryIdentity,
) -> Result<serde_json::Value, DecapodError> {
    let connector = attach_account_request_proof_signer(
        connector.clone(),
        project_root,
        &identity.canonical_name,
    )?;
    connector
        .account_request(
            memoria_core::data_handler::AccountOperation::DeviceStepUp,
            &serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
            }),
            bearer,
            None,
        )
        .map_err(|error| transport_error_for_repository(error, Some(&identity.canonical_name)))
}

pub fn revoke(
    project_root: &Path,
    identity: &RepositoryIdentity,
    all: bool,
    device_id: Option<&str>,
    session_logout: bool,
    local_only: bool,
) -> Result<serde_json::Value, DecapodError> {
    if local_only && session_logout {
        return Err(DecapodError::ValidationError(
            "CONFLICTING_FLAGS: --local-only cannot be combined with --session-logout".into(),
        ));
    }
    let origin = selected_origin()?;
    let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
        &origin,
        &identity.canonical_name,
        project_root,
    )?;
    let existing_key = key_store.load()?;
    let existing_jkt = existing_key.as_ref().map(|k| k.jkt.clone());
    let stored_device_key_id = existing_jkt
        .as_deref()
        .and_then(|jkt| key_store.registered_device_key_id(jkt));
    let requested_device_id = device_id.map(str::trim).filter(|s| !s.is_empty());
    let matches_local = match requested_device_id {
        None => true,
        Some(target) => {
            existing_jkt.as_deref() == Some(target)
                || stored_device_key_id.as_deref() == Some(target)
        }
    };

    let store = SessionStore::for_project(&origin, &identity.canonical_name, project_root)?;
    let mut guard = store.lock(LOCK_TIMEOUT)?;
    let sidecar_dpop = {
        #[cfg(feature = "supabase-cloud")]
        {
            guard.device_session(&identity.canonical_name)?
        }
        #[cfg(not(feature = "supabase-cloud"))]
        {
            None::<crate::core::cloud_session::Session>
        }
    };
    let has_session = guard.state().session.is_some() || sidecar_dpop.is_some();

    if let Some(target) = requested_device_id
        && !matches_local
        && (local_only || session_logout || !has_session)
        && existing_jkt.is_some()
    {
        return Err(DecapodError::ValidationError(format!(
            "DEVICE_KEY_NOT_FOUND: requested device key '{}' does not match enrolled device '{}'",
            target,
            existing_jkt.as_deref().unwrap_or_default()
        )));
    }

    if local_only {
        key_store.delete()?;
        key_store.clear_registered_device_key_id();
        guard.clear_for_restart()?;
        return Ok(serde_json::json!({
            "schema_version": "decapod.cloud.revoke.v1",
            "repository": identity.canonical_name,
            "operation": "local_only",
            "local_only": true,
            "all_scopes": all,
            "revoked_device_jkt": existing_jkt,
            "revoked_device_key_id": stored_device_key_id,
            "remote_revoked": false,
            "status": "revoked",
        }));
    }

    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut remote_revoked = false;
    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut operation = "local_orphan_cleanup";
    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut warnings: Vec<crate::core::propodus::CloudMetadataWarning> = Vec::new();
    #[cfg_attr(not(feature = "supabase-cloud"), allow(unused_mut))]
    let mut revoked_device_key_id = stored_device_key_id.clone();

    if session_logout && !has_session {
        return Err(diagnostic(
            CloudAuthStatus::AuthRequired,
            "Session logout requires an active saved cloud session.",
            "Run `decapod cloud login` first, or use `decapod cloud revoke --local-only` to clear local device state.",
        ));
    }

    #[cfg(feature = "supabase-cloud")]
    if guard.state().session.is_some() || sidecar_dpop.is_some() {
        use memoria_core::data_handler::{AccountOperation, CloudResponseMetadata};

        let state_session = guard.state().session.clone();
        let is_dpop_session_token = state_session
            .as_ref()
            .is_some_and(|session| session.access_token.starts_with("dpc_at_"));
        let use_session_logout = session_logout
            || ((is_dpop_session_token || (sidecar_dpop.is_some() && state_session.is_none()))
                && !all
                && requested_device_id.is_none());

        let (connector, discover_meta) =
            memoria_core::data_handler::CloudConnector::discover_with_metadata(&origin)
                .map_err(|error| transport_error_for_read(error, Some(&identity.canonical_name)))?;
        let mut connector = attach_read_retry_budget(connector);
        warnings.extend(crate::core::propodus::warnings_from_cloud_metadata(
            &discover_meta,
        ));

        let (bearer_for_revoke, payload) = if use_session_logout {
            operation = "logout";
            let logout_session = sidecar_dpop
                .clone()
                .filter(|s| crate::core::cloud_dpop::is_dpop_access_token(&s.access_token))
                .or_else(|| {
                    state_session
                        .clone()
                        .filter(|s| crate::core::cloud_dpop::is_dpop_access_token(&s.access_token))
                })
                .or(state_session)
                .ok_or_else(|| {
                    diagnostic(
                        CloudAuthStatus::AuthRequired,
                        "Session logout requires an active saved cloud session.",
                        "Run `decapod cloud login` first, or use `decapod cloud revoke --local-only` to clear local device state.",
                    )
                })?;
            let signer = crate::core::cloud_dpop::resolve_request_proof_signer_for_bearer(
                connector.origin(),
                &identity.canonical_name,
                project_root,
                &logout_session.access_token,
                true,
            )?
            .ok_or_else(|| {
                diagnostic(
                    CloudAuthStatus::KeyLost,
                    "DPoP session logout requires an enrolled local device key to sign the proof.",
                    "Use `decapod cloud revoke --local-only` to clear local state, then run `decapod cloud login --restart`.",
                )
            })?;
            connector = connector
                .with_device_gateway()
                .with_strict_request_proof()
                .with_proof_signer(signer);
            (
                logout_session.access_token,
                serde_json::json!({
                    "version": 1,
                    "project_id": identity.canonical_name,
                    "action": "logout",
                }),
            )
        } else if all {
            let human_session = state_session.ok_or_else(|| {
                diagnostic(
                    CloudAuthStatus::AuthRequired,
                    "Revoking all device keys requires a human managed session.",
                    "Run `decapod cloud login` first, or use `--session-logout` / `--local-only`.",
                )
            })?;
            connector = attach_account_request_proof_signer_for_guard(
                connector,
                project_root,
                &guard,
                identity,
            )?;
            operation = "revoke_all";
            (
                human_session.access_token,
                serde_json::json!({
                    "version": 1,
                    "project_id": identity.canonical_name,
                    "action": "revoke_all",
                    "revoke_all": true,
                }),
            )
        } else {
            let human_session = state_session.ok_or_else(|| {
                diagnostic(
                    CloudAuthStatus::AuthRequired,
                    "Revoking a device key requires a human managed session.",
                    "Run `decapod cloud login` first, or use `--session-logout` / `--local-only`.",
                )
            })?;
            connector = attach_account_request_proof_signer_for_guard(
                connector,
                project_root,
                &guard,
                identity,
            )?;
            operation = "revoke_key";
            let target_key_id = requested_device_id
                .filter(|t| existing_jkt.as_deref() != Some(*t))
                .map(ToOwned::to_owned)
                .or_else(|| stored_device_key_id.clone());
            revoked_device_key_id = target_key_id.clone();
            let mut body = serde_json::json!({
                "version": 1,
                "project_id": identity.canonical_name,
                "action": "revoke_key",
                "revoke_all": false,
            });
            if let Some(key_id) = target_key_id {
                body["device_key_id"] = serde_json::json!(key_id);
            }
            if matches_local && let Some(jkt) = existing_jkt.as_deref() {
                body["jwk_thumbprint"] = serde_json::json!(jkt);
            }
            (human_session.access_token, body)
        };

        let mut req_meta = CloudResponseMetadata::default();
        // Fail closed without deleting local key/session if remote revocation fails,
        // so the command remains safely retryable.
        connector
            .account_request_with_metadata(
                AccountOperation::DeviceRevoke,
                &payload,
                &bearer_for_revoke,
                None,
                None,
                &mut req_meta,
            )
            .map_err(transport_error)?;
        warnings.extend(crate::core::propodus::warnings_from_cloud_metadata(
            &req_meta,
        ));
        remote_revoked = true;
    }

    if operation == "logout" {
        guard.clear_for_restart()?;
        return Ok(serde_json::json!({
            "schema_version": "decapod.cloud.revoke.v1",
            "repository": identity.canonical_name,
            "operation": operation,
            "local_only": false,
            "all_scopes": false,
            "device_key_preserved": existing_jkt.is_some(),
            "revoked_device_jkt": existing_jkt,
            "remote_revoked": remote_revoked,
            "warnings": warnings,
            "status": "revoked",
        }));
    }

    if all || matches_local {
        key_store.delete()?;
        key_store.clear_registered_device_key_id();
    }
    if all || requested_device_id.is_none() || matches_local {
        guard.clear_for_restart()?;
    }
    Ok(serde_json::json!({
        "schema_version": "decapod.cloud.revoke.v1",
        "repository": identity.canonical_name,
        "operation": operation,
        "local_only": false,
        "all_scopes": all,
        "revoked_device_jkt": if matches_local { existing_jkt } else { None },
        "revoked_device_key_id": revoked_device_key_id,
        "remote_revoked": remote_revoked,
        "warnings": warnings,
        "status": "revoked",
    }))
}

#[cfg(all(test, feature = "supabase-cloud"))]
mod cloud_admin_client_tests {
    use super::*;
    use memoria_core::data_handler::{AdapterErrorKind, DactylError};

    #[test]
    fn knowledge_refs_are_exact_branches_or_tags() {
        for (raw, expected) in [
            ("main", "refs/heads/main"),
            ("refs/heads/tools/ui", "refs/heads/tools/ui"),
            ("refs/tags/v1", "refs/tags/v1"),
        ] {
            assert_eq!(knowledge_ref_name(raw).unwrap(), expected);
        }
        for raw in [
            "",
            " main",
            "main ",
            "refs/decapod/frontier/active",
            "refs/heads/",
            "a//b",
            "../x",
            "branch.lock",
            ".private",
            "x/.y",
            "main^",
            "a:b",
        ] {
            assert!(knowledge_ref_name(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn knowledge_ref_requires_one_bound_non_null_result() {
        use memoria_core::storage_backend::RefState;
        let name = "refs/heads/main";
        let resolve = |refs: &[RefState]| exact_knowledge_ref("owner/project", name, refs);
        let mut row = RefState {
            ref_name: name.into(),
            target_oid: "a".repeat(40),
            generation: 1,
            updated_by: "private".into(),
            updated_at: "private".into(),
        };
        for width in [40, 64] {
            row.target_oid = "a".repeat(width);
            assert_eq!(
                resolve(std::slice::from_ref(&row)).unwrap(),
                serde_json::json!({
                    "project":"owner/project","ref":name,"generation":1,"oid":row.target_oid
                })
            );
        }
        assert!(resolve(&[]).is_err());
        assert!(resolve(&[row.clone(), row.clone()]).is_err());
        for oid in [
            "0".repeat(40),
            "0".repeat(64),
            "f".repeat(39),
            "z".repeat(40),
        ] {
            let error = resolve(&[RefState {
                target_oid: oid.clone(),
                ..row.clone()
            }])
            .unwrap_err();
            assert!(!error.to_string().contains(&oid));
        }
        assert!(
            resolve(&[RefState {
                generation: 0,
                ..row.clone()
            }])
            .is_err()
        );
        assert!(
            resolve(&[RefState {
                ref_name: "refs/tags/main".into(),
                ..row
            }])
            .is_err()
        );
    }

    fn fake_jwt(payload_json: serde_json::Value) -> String {
        let header = crate::core::cloud_dpop::base64url_encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload =
            crate::core::cloud_dpop::base64url_encode(payload_json.to_string().as_bytes());
        format!("{header}.{payload}.sig")
    }

    #[test]
    fn admin_transport_error_distinguishes_outcome_unknown_between_mutations_and_reads() {
        let err = DactylError::Adapter {
            kind: AdapterErrorKind::Timeout,
            code: None,
            message: "remote state uncertain: timed out".into(),
        };
        let mut_err = admin_transport_error(err, Some("owner/repo"), true, true, Some("dpc_at_x"));
        match mut_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::OutcomeUnknown);
                assert_eq!(diag.error_code_str(), Some("outcome_unknown"));
            }
            other => panic!("expected CloudAuth OutcomeUnknown, got {other:?}"),
        }

        let read_transport = DactylError::Adapter {
            kind: AdapterErrorKind::Timeout,
            code: None,
            message: "cloud authentication timed out".into(),
        };
        let read_err =
            admin_transport_error(read_transport, Some("owner/repo"), false, false, None);
        match read_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::Offline);
            }
            other => panic!("expected CloudAuth Offline for read, got {other:?}"),
        }

        // Read-only billing probe (`decapod cloud orgs` -> AccountOperation::Manage `status`)
        // must preserve structured `billing_not_configured` even when Dactyl tags the
        // transport operation with `MutationOutcome::Uncertain`.
        let uncertain_billing = DactylError::Adapter {
            kind: AdapterErrorKind::Unavailable,
            code: Some("billing_not_configured".into()),
            message: "remote state uncertain: billing_not_configured".into(),
        };
        let billing_err =
            admin_transport_error(uncertain_billing, Some("owner/repo"), false, false, None);
        match billing_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::ProviderUnavailable);
                assert_eq!(diag.error_code_str(), Some("billing_not_configured"));
            }
            other => panic!("expected ProviderUnavailable billing_not_configured, got {other:?}"),
        }

        // `400 invalid_request` must map to ActionRequired (`invalid_request`), never
        // `AuthRequired`, so `account_result` does not destroy a valid live session.
        let invalid_req = DactylError::Adapter {
            kind: AdapterErrorKind::Authentication,
            code: Some("invalid_request".into()),
            message: "invalid_request".into(),
        };
        let invalid_err =
            admin_transport_error(invalid_req, Some("owner/repo"), false, false, None);
        match invalid_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::ActionRequired);
                assert_eq!(diag.error_code_str(), Some("invalid_request"));
            }
            other => panic!("expected ActionRequired invalid_request, got {other:?}"),
        }
    }

    #[test]
    fn admin_maintenance_for_uncertain_mutation_requires_readback() {
        let err = DactylError::Adapter {
            kind: AdapterErrorKind::Unavailable,
            code: Some("maintenance".into()),
            message: "remote post-send failure (commit outcome uncertain): fixture operation"
                .into(),
        };
        let result = admin_transport_error(err, None, true, false, None);
        let DecapodError::CloudAuth(diagnostic) = result else {
            panic!("expected a structured Cloud diagnostic");
        };
        assert_eq!(
            diagnostic.effective_failure_class(),
            CloudFailureClass::UnknownMutationOutcome
        );
        assert_eq!(diagnostic.readback_required, Some(true));
    }

    #[test]
    fn admin_transport_error_surfaces_mfa_step_up_vs_admin_required_on_aal2_ops() {
        let aal1_jwt = fake_jwt(serde_json::json!({ "sub": "u1", "aal": "aal1" }));
        let err_403 = DactylError::Adapter {
            kind: AdapterErrorKind::Authorization,
            code: None,
            message: "cloud authentication request was rejected".into(),
        };
        let mfa_diag =
            admin_transport_error(err_403, Some("owner/repo"), true, true, Some(&aal1_jwt));
        match mfa_diag {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::MfaRequired);
                assert_eq!(diag.error_code_str(), Some("mfa_step_up_required"));
            }
            other => panic!("expected MfaRequired, got {other:?}"),
        }

        let aal2_jwt = fake_jwt(serde_json::json!({ "sub": "u1", "aal": "aal2" }));
        let err_403_admin = DactylError::Adapter {
            kind: AdapterErrorKind::Authorization,
            code: None,
            message: "cloud authentication request was rejected".into(),
        };
        let admin_diag = admin_transport_error(
            err_403_admin,
            Some("owner/repo"),
            true,
            true,
            Some(&aal2_jwt),
        );
        match admin_diag {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::Unauthorized);
                assert_eq!(diag.error_code_str(), Some("admin_required"));
            }
            other => panic!("expected Unauthorized admin_required, got {other:?}"),
        }
    }

    #[test]
    fn diagnostic_for_status_code_maps_admin_and_mfa_codes() {
        let mfa = diagnostic_for_status_code("mfa_step_up_required", None).unwrap();
        assert_eq!(mfa.status, CloudAuthStatus::MfaRequired);
        assert_eq!(mfa.error_code_str(), Some("mfa_step_up_required"));

        let owner = diagnostic_for_status_code("owner_required", None).unwrap();
        assert_eq!(owner.status, CloudAuthStatus::Unauthorized);
        assert_eq!(owner.error_code_str(), Some("owner_required"));

        let quar = diagnostic_for_status_code("provider_quarantined", None).unwrap();
        assert_eq!(quar.status, CloudAuthStatus::ActionRequired);
        assert_eq!(quar.error_code_str(), Some("provider_quarantined"));
    }

    #[test]
    fn dactyl_019_problem_codes_and_staged_first_party_origin_helpers() {
        assert_eq!(FIRST_PARTY_CLOUD_ORIGIN, "https://api.decapodlabs.ai");
        assert_eq!(FIRST_PARTY_AUTH_PATH, "/auth");
        assert_eq!(FIRST_PARTY_REPO_PATH_PREFIX, "/decapod");

        let cfg = memoria_core::data_handler::SupabaseRpcConfig::v1(
            FIRST_PARTY_CLOUD_ORIGIN,
            "sb_publishable_fixture",
        );
        let connector =
            memoria_core::data_handler::CloudConnector::with_config(cfg).expect("connector");
        assert_eq!(
            canonical_auth_url(&connector).expect("auth url"),
            "https://api.decapodlabs.ai/auth"
        );
        let identity = RepositoryIdentity {
            owner: "DecapodLabs".to_string(),
            repository: "decapod".to_string(),
            canonical_name: "DecapodLabs/decapod".to_string(),
            remote_url: "https://github.com/DecapodLabs/decapod.git".to_string(),
        };
        assert_eq!(
            canonical_repository_url(&connector, &identity).expect("repo url"),
            "https://api.decapodlabs.ai/decapod/DecapodLabs/decapod"
        );

        for (code, expected_status) in [
            ("dpop_aud_mismatch", CloudAuthStatus::AuthRequired),
            ("use_dpop_nonce", CloudAuthStatus::AuthRequired),
            ("device_key_expired", CloudAuthStatus::DeviceRevoked),
            ("device_not_enrolled", CloudAuthStatus::DeviceRevoked),
            ("refresh_reuse_detected", CloudAuthStatus::Revoked),
            ("expired_credential", CloudAuthStatus::Revoked),
            ("grant_revoked", CloudAuthStatus::RepositoryDenied),
            ("grant_expired", CloudAuthStatus::RepositoryDenied),
            ("scope_denied", CloudAuthStatus::RepositoryDenied),
            ("repo_access_denied", CloudAuthStatus::RepositoryDenied),
            ("paid_seat_required", CloudAuthStatus::EntitlementDenied),
            ("seat_capacity_exceeded", CloudAuthStatus::QuotaExceeded),
            ("tenant_upgrade_required", CloudAuthStatus::ActionRequired),
            ("tenant_upgrading", CloudAuthStatus::PendingFulfillment),
            ("tenant_suspended", CloudAuthStatus::Unauthorized),
            ("tenant_archived", CloudAuthStatus::RepositoryDenied),
            ("org_recovery_required", CloudAuthStatus::ActionRequired),
            ("policy_template_conflict", CloudAuthStatus::ActionRequired),
            (
                "provenance_origin_mismatch",
                CloudAuthStatus::ProviderUnavailable,
            ),
            ("idempotency_conflict", CloudAuthStatus::ActionRequired),
            ("idempotency_in_progress", CloudAuthStatus::ActionRequired),
            ("version_conflict", CloudAuthStatus::ActionRequired),
            ("transaction_aborted", CloudAuthStatus::ProviderUnavailable),
        ] {
            let diag = diagnostic_for_status_code(code, Some("DecapodLabs/decapod"))
                .unwrap_or_else(|| panic!("missing diagnostic for `{code}`"));
            assert_eq!(diag.status, expected_status, "wrong status for `{code}`");
            assert_eq!(diag.error_code_str(), Some(code), "wrong code for `{code}`");
        }

        let collaborator_denials = [
            (
                "admin_approval_required",
                CloudAuthStatus::AdminApprovalRequired,
            ),
            (
                "repository_capacity_exhausted",
                CloudAuthStatus::QuotaExceeded,
            ),
            ("repository_not_approved", CloudAuthStatus::RepositoryDenied),
            (
                "seat_available_for_assignment",
                CloudAuthStatus::AdminApprovalRequired,
            ),
            (
                "repository_access_denied",
                CloudAuthStatus::RepositoryDenied,
            ),
        ];
        for (code, expected_status) in collaborator_denials {
            let diag = diagnostic_for_status_code(code, Some("DecapodLabs/decapod"))
                .unwrap_or_else(|| panic!("missing diagnostic for `{code}`"));
            assert_eq!(diag.status, expected_status, "wrong status for `{code}`");
            assert_eq!(diag.error_code_str(), Some(code), "wrong code for `{code}`");
            assert!(
                diag.enrollment_url.is_none(),
                "collaborator denial `{code}` must not prompt duplicate org purchase"
            );
            assert!(
                diag.next_action.contains(
                    "Contact your organization administrator to request access to this repository."
                ),
                "missing administrator contact guidance for `{code}`: {}",
                diag.next_action
            );
        }

        let signup = diagnostic_for_status_code("signup_required", Some("DecapodLabs/decapod"))
            .expect("signup_required diagnostic");
        assert_eq!(signup.status, CloudAuthStatus::PaymentRequired);
        assert!(signup.enrollment_url.is_some());

        let reserve_exhausted = diagnostic_for_status_code(
            "repository_reservation_exhausted",
            Some("DecapodLabs/decapod"),
        )
        .expect("repository_reservation_exhausted diagnostic");
        assert_eq!(reserve_exhausted.status, CloudAuthStatus::QuotaExceeded);
        assert!(reserve_exhausted.enrollment_url.is_some());

        let bind_ready = diagnostic_for_status_code(
            "reservation_available_for_binding",
            Some("DecapodLabs/decapod"),
        )
        .expect("reservation_available_for_binding diagnostic");
        assert_eq!(bind_ready.status, CloudAuthStatus::ActionRequired);
        assert!(
            bind_ready
                .next_action
                .contains("Darkmatter Settings -> Repositories")
        );
        assert!(!bind_ready.next_action.contains("Darkmatter Admin"));

        let order_pending =
            diagnostic_for_status_code("order_pending", Some("DecapodLabs/decapod"))
                .expect("order_pending diagnostic");
        assert_eq!(order_pending.status, CloudAuthStatus::PendingFulfillment);

        let uncertain_repo_err = transport_error_for_repository(
            DactylError::Adapter {
                kind: AdapterErrorKind::Timeout,
                code: None,
                message: "remote post-send failure (commit outcome uncertain): after send".into(),
            },
            Some("DecapodLabs/decapod"),
        );
        match uncertain_repo_err {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::OutcomeUnknown);
                assert_eq!(diag.error_code_str(), Some("outcome_unknown"));
            }
            other => panic!("expected OutcomeUnknown, got {other:?}"),
        }

        // Read timeout maps via OperationalAction::Retry -> Offline (never false OutcomeUnknown).
        let read_timeout = DactylError::Adapter {
            kind: AdapterErrorKind::Timeout,
            code: None,
            message: "connect timeout before dispatch".into(),
        };
        assert_eq!(
            read_timeout
                .operational_disposition(memoria_core::data_handler::OperationKind::Read)
                .action(),
            memoria_core::data_handler::OperationalAction::Retry
        );
        match transport_error_for_operation(
            read_timeout,
            Some("DecapodLabs/decapod"),
            memoria_core::data_handler::OperationKind::Read,
        ) {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::Offline);
            }
            other => panic!("expected Offline on read timeout, got {other:?}"),
        }

        // Conflict maps via OperationalAction::InspectAndDecide -> ActionRequired/Conflict.
        let conflict_err = DactylError::Adapter {
            kind: AdapterErrorKind::Conflict,
            code: None,
            message: "stale optimistic lock".into(),
        };
        assert_eq!(
            conflict_err
                .operational_disposition(memoria_core::data_handler::OperationKind::Write)
                .action(),
            memoria_core::data_handler::OperationalAction::InspectAndDecide
        );
        match transport_error_for_operation(
            conflict_err,
            Some("DecapodLabs/decapod"),
            memoria_core::data_handler::OperationKind::Write,
        ) {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::ActionRequired);
                assert_eq!(diag.error_code_str(), Some("conflict"));
            }
            other => panic!("expected Conflict/ActionRequired, got {other:?}"),
        }

        // Authorization / 402 maps via OperationalAction::Stop -> RepositoryDenied / PaymentRequired.
        let denied_err = DactylError::Adapter {
            kind: AdapterErrorKind::Authorization,
            code: Some("repository_access_denied".into()),
            message: "denied".into(),
        };
        assert_eq!(
            denied_err
                .operational_disposition(memoria_core::data_handler::OperationKind::Write)
                .action(),
            memoria_core::data_handler::OperationalAction::Stop
        );
        match transport_error_for_operation(
            denied_err,
            Some("DecapodLabs/decapod"),
            memoria_core::data_handler::OperationKind::Write,
        ) {
            DecapodError::CloudAuth(diag) => {
                assert_eq!(diag.status, CloudAuthStatus::RepositoryDenied);
                assert_eq!(diag.error_code_str(), Some("repository_access_denied"));
            }
            other => panic!("expected RepositoryDenied, got {other:?}"),
        }
    }

    #[test]
    fn billing_error_codes_map_to_explicit_diagnostics_instead_of_repository_denied() {
        let overage =
            diagnostic_for_status_code("overage_not_enabled", Some("DecapodLabs/decapod"))
                .expect("overage_not_enabled diagnostic");
        assert_eq!(overage.status, CloudAuthStatus::QuotaExceeded);
        assert_eq!(overage.error_code_str(), Some("overage_not_enabled"));
        assert_ne!(overage.status, CloudAuthStatus::RepositoryDenied);

        let disabled =
            diagnostic_for_status_code("paid_overages_disabled", Some("DecapodLabs/decapod"))
                .expect("paid_overages_disabled diagnostic");
        assert_eq!(disabled.status, CloudAuthStatus::ProviderUnavailable);
        assert_eq!(disabled.error_code_str(), Some("paid_overages_disabled"));
        assert_ne!(disabled.status, CloudAuthStatus::RepositoryDenied);

        let pending = diagnostic_for_status_code("payment_pending", Some("DecapodLabs/decapod"))
            .expect("payment_pending diagnostic");
        assert_eq!(pending.status, CloudAuthStatus::PendingFulfillment);
        assert_eq!(pending.error_code_str(), Some("payment_pending"));
        assert_ne!(pending.status, CloudAuthStatus::RepositoryDenied);

        let binding =
            diagnostic_for_status_code("billing_binding_required", Some("DecapodLabs/decapod"))
                .expect("billing_binding_required diagnostic");
        assert_eq!(binding.status, CloudAuthStatus::ActionRequired);
        assert_eq!(binding.error_code_str(), Some("billing_binding_required"));
        assert_eq!(
            binding.enrollment_url.as_deref(),
            Some(
                "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=DecapodLabs%2Fdecapod"
            )
        );
        assert_ne!(binding.status, CloudAuthStatus::RepositoryDenied);

        let live_sale =
            diagnostic_for_status_code("live_sale_disabled", Some("DecapodLabs/decapod"))
                .expect("live_sale_disabled diagnostic");
        assert_eq!(live_sale.status, CloudAuthStatus::ProviderUnavailable);
        assert_eq!(live_sale.error_code_str(), Some("live_sale_disabled"));

        // Verify Authorization transport errors carrying these codes do NOT fall through
        // to generic RepositoryDenied.
        for (code, expected_status) in [
            ("overage_not_enabled", CloudAuthStatus::QuotaExceeded),
            (
                "paid_overages_disabled",
                CloudAuthStatus::ProviderUnavailable,
            ),
            ("payment_pending", CloudAuthStatus::PendingFulfillment),
            ("billing_binding_required", CloudAuthStatus::ActionRequired),
        ] {
            let err = DactylError::Adapter {
                kind: AdapterErrorKind::Authorization,
                code: Some(code.into()),
                message: code.into(),
            };
            match transport_error_for_repository(err, Some("DecapodLabs/decapod")) {
                DecapodError::CloudAuth(diag) => {
                    assert_eq!(diag.status, expected_status, "wrong status for `{code}`");
                    assert_eq!(diag.error_code_str(), Some(code), "wrong code for `{code}`");
                }
                other => panic!("expected CloudAuth for `{code}`, got {other:?}"),
            }
        }

        assert_eq!(
            pricing_enrollment_url(Some("DecapodLabs/decapod")),
            "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=DecapodLabs%2Fdecapod"
        );
        assert_eq!(pricing_enrollment_url(None), CLOUD_PRICING_URL);
        assert_eq!(pricing_enrollment_url(Some("../bad")), CLOUD_PRICING_URL);
        assert_eq!(
            signup_enrollment_url(Some("DecapodLabs/decapod")),
            "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=DecapodLabs%2Fdecapod"
        );
        assert_eq!(signup_enrollment_url(None), CLOUD_SIGNUP_URL);
        assert_eq!(signup_enrollment_url(Some("../bad")), CLOUD_SIGNUP_URL);
        assert_eq!(
            darkmatter_destination_url(Some("DecapodLabs/decapod"), Some("mfa")),
            "https://decapodlabs.ai/darkmatter/?step=mfa&repo=DecapodLabs%2Fdecapod"
        );
        assert_eq!(
            darkmatter_destination_url(None, Some("mfa")),
            "https://decapodlabs.ai/darkmatter/?step=mfa"
        );
        assert_eq!(
            darkmatter_destination_url(Some("DecapodLabs/decapod"), Some("bad/step?x=1")),
            "https://decapodlabs.ai/darkmatter/?repo=DecapodLabs%2Fdecapod"
        );
        for generated in [
            pricing_enrollment_url(Some("DecapodLabs/decapod")),
            pricing_enrollment_url(None),
            signup_enrollment_url(Some("DecapodLabs/decapod")),
            signup_enrollment_url(None),
            darkmatter_destination_url(Some("DecapodLabs/decapod"), Some("mfa")),
        ] {
            assert!(
                !generated.contains("/pricing"),
                "retired /pricing in {generated}"
            );
            assert!(
                !generated.contains("/signup"),
                "retired /signup in {generated}"
            );
            assert!(
                !generated.contains("/admin"),
                "retired /admin in {generated}"
            );
            assert!(
                !generated.contains("/auth/github"),
                "dead /auth/github in {generated}"
            );
            assert!(
                !generated.contains('$'),
                "hardcoded price symbol in {generated}"
            );
        }
        for code in [
            "registration_required",
            "provider_link_stepup_required",
            "reservation_available_for_binding",
            "resource_limit",
            "quota_exceeded",
            "overage_cap_exhausted",
            "overage_not_enabled",
            "provider_disabled",
        ] {
            let diag = diagnostic_for_status_code(code, Some("DecapodLabs/decapod"))
                .unwrap_or_else(|| panic!("expected diagnostic for `{code}`"));
            assert!(
                !diag.next_action.contains("Darkmatter Admin"),
                "stale Darkmatter Admin label in `{code}`: {}",
                diag.next_action
            );
        }
    }

    #[test]
    fn device_proof_required_maps_to_key_lost_and_preserves_ready_session() {
        let diag = diagnostic_for_status_code("device_proof_required", Some("DecapodLabs/decapod"))
            .expect("device_proof_required diagnostic");
        assert_eq!(diag.status, CloudAuthStatus::KeyLost);
        assert_eq!(diag.error_code_str(), Some("dpop_proof_required"));

        let temp = tempfile::TempDir::new().expect("tempdir");
        let repo_root = temp.path().join("repo");
        let xdg_root = temp.path().join("xdg");
        std::fs::create_dir_all(&repo_root).expect("repo dir");
        std::fs::create_dir_all(&xdg_root).expect("xdg dir");
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repo_root)
                .status()
                .expect("git init")
                .success()
        );

        let _env_guard = StrictTestEnvGuard::set(&[
            ("XDG_DATA_HOME", Some(xdg_root.to_str().unwrap())),
            ("DECAPOD_CLOUD_KEYSTORE_POLICY", Some("file")),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", None),
        ]);

        let store =
            SessionStore::for_project(FIRST_PARTY_CLOUD_ORIGIN, "DecapodLabs/decapod", &repo_root)
                .expect("session store");
        let mut guard = store.lock(LOCK_TIMEOUT).expect("lock");
        let ready = SessionState {
            phase: Phase::Ready,
            session: Some(Session {
                access_token: fake_jwt(serde_json::json!({ "sub": "u1", "aal": "aal2" })),
                refresh_token: Some("refresh_fixture".into()),
                expires_at: now() + 3600,
            }),
            ..Default::default()
        };
        guard.replace(ready).expect("seed ready session");

        let preflight_err = transport_error_for_read(
            DactylError::Adapter {
                kind: AdapterErrorKind::Authentication,
                code: Some("device_proof_required".into()),
                message: "local preflight: operation requires a DPoP proof signer".into(),
            },
            Some("DecapodLabs/decapod"),
        );
        let res: Result<(), DecapodError> = account_result(&mut guard, Err(preflight_err));
        match res {
            Err(DecapodError::CloudAuth(err_diag)) => {
                assert_eq!(err_diag.status, CloudAuthStatus::KeyLost);
                assert_eq!(err_diag.error_code_str(), Some("dpop_proof_required"));
            }
            other => panic!("expected CloudAuth KeyLost, got {other:?}"),
        }
        assert_eq!(
            guard.state().phase,
            Phase::Ready,
            "local device_proof_required preflight failure must not wipe a valid saved human session"
        );
        assert!(guard.state().session.is_some());

        // First-party origin defaults to strict request proof and attaches an
        // ephemeral signer without writing an unenrolled key to DeviceKeyStore.
        let cfg = memoria_core::data_handler::SupabaseRpcConfig::v1(
            FIRST_PARTY_CLOUD_ORIGIN,
            "sb_publishable_fixture",
        );
        let first_party =
            memoria_core::data_handler::CloudConnector::with_config(cfg).expect("connector");
        assert!(first_party.requires_request_proof());
        let attached =
            attach_account_request_proof_signer(first_party, &repo_root, "DecapodLabs/decapod")
                .expect("attach strict account signer");
        assert!(attached.requires_request_proof());
        let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
            FIRST_PARTY_CLOUD_ORIGIN,
            "DecapodLabs/decapod",
            &repo_root,
        )
        .expect("key store");
        assert!(
            key_store.load().expect("load").is_none(),
            "ephemeral pre-enrollment account proof must not persist an unenrolled device key"
        );
    }

    static STRICT_TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct StrictTestEnvGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl StrictTestEnvGuard {
        fn set(vars: &[(&'static str, Option<&str>)]) -> Self {
            let lock = STRICT_TEST_ENV_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut saved = Vec::with_capacity(vars.len());
            for (key, value) in vars {
                saved.push((*key, std::env::var_os(key)));
                unsafe {
                    match value {
                        Some(v) => std::env::set_var(key, v),
                        None => std::env::remove_var(key),
                    }
                }
            }
            Self { _lock: lock, saved }
        }
    }

    impl Drop for StrictTestEnvGuard {
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..).rev() {
                unsafe {
                    match value {
                        Some(v) => std::env::set_var(key, v),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }

    #[test]
    fn strict_request_proof_account_ops_and_cold_start_enrollment_round_trip() {
        use std::collections::BTreeMap;
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        const REPO: &str = "DecapodLabs/strict-proof-fixture";
        const CHALLENGE_ID: &str = "11111111-1111-4111-8111-111111111111";
        const DEVICE_KEY_ID: &str = "22222222-2222-4222-8222-222222222222";

        struct ServerState {
            origin: String,
            human_jwt: String,
            fail_challenge_with_mfa: bool,
            require_dpop_on_account_ops: bool,
            nonce_challenges_issued: usize,
            enrolled_jkt: Option<String>,
            verified_paths: Vec<String>,
        }

        let human_jwt = fake_jwt(serde_json::json!({ "sub": "user-2499", "aal": "aal2" }));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        listener.set_nonblocking(true).expect("nonblocking");
        let origin = format!("http://{}", listener.local_addr().unwrap());

        let state = Arc::new(Mutex::new(ServerState {
            origin: origin.clone(),
            human_jwt: human_jwt.clone(),
            fail_challenge_with_mfa: true,
            require_dpop_on_account_ops: true,
            nonce_challenges_issued: 0,
            enrolled_jkt: None,
            verified_paths: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state_bg = Arc::clone(&state);
        let stop_bg = Arc::clone(&stop);

        let server_handle = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut bytes = Vec::new();
                let body_start = loop {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buf) else {
                        break 0;
                    };
                    if n == 0 {
                        break 0;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                if body_start == 0 {
                    continue;
                }
                let header_raw = String::from_utf8_lossy(&bytes[..body_start]).to_string();
                let mut headers = BTreeMap::new();
                for line in header_raw.lines().skip(1) {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let content_len: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                while bytes.len() < body_start + content_len {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buf) else {
                        break;
                    };
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                }
                let first_line = header_raw.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("POST");
                let path = parts.next().unwrap_or("");
                let auth = headers.get("authorization").cloned().unwrap_or_default();
                let dpop = headers.get("dpop").cloned();
                let now_secs = now();

                let mut st = state_bg.lock().unwrap();
                let expected_url = format!("{}{}", st.origin, path);
                let expected_auth = if path.ends_with("/device-revoke") {
                    format!("DPoP {}", st.human_jwt)
                } else {
                    format!("Bearer {}", st.human_jwt)
                };
                let mut extra_headers = String::new();

                let (status, resp) = if auth != expected_auth {
                    (401, serde_json::json!({"error": {"code": "invalid_token"}}))
                } else if !st.require_dpop_on_account_ops
                    && path == "/functions/v1/decapod-onboarding/device-challenge"
                    && dpop.is_none()
                {
                    (
                        200,
                        serde_json::json!({
                            "version": 1,
                            "challenge_id": CHALLENGE_ID,
                            "nonce": "strict-challenge-nonce-2499",
                            "audience": st.origin,
                        }),
                    )
                } else if let Some(proof_jwt) = dpop.as_deref() {
                    let expected_nonce = if path.ends_with("/device-enroll") {
                        Some("strict-challenge-nonce-2499")
                    } else {
                        None
                    };
                    let expected_aud = if path.ends_with("/device-enroll") {
                        Some(st.origin.as_str())
                    } else {
                        None
                    };
                    match crate::core::cloud_dpop::verify_dpop_proof(
                        proof_jwt,
                        method,
                        &expected_url,
                        Some(&st.human_jwt),
                        expected_nonce,
                        expected_aud,
                        now_secs,
                    ) {
                        Err(err) => (
                            401,
                            serde_json::json!({
                                "error": {
                                    "code": "invalid_dpop_proof",
                                    "message": err.to_string(),
                                }
                            }),
                        ),
                        Ok(claims) => {
                            st.verified_paths.push(path.to_string());
                            match path {
                                "/functions/v1/decapod-onboarding/account-status" => (
                                    200,
                                    serde_json::json!({
                                        "version": 1,
                                        "account_id": "00000000-0000-4000-8000-000000000404",
                                        "project_id": REPO,
                                        "repository": REPO,
                                        "organization_id": "00000000-0000-4000-8000-000000000001",
                                        "status": "active",
                                        "backend_authorized": true,
                                    }),
                                ),
                                "/functions/v1/decapod-onboarding/device-challenge" => {
                                    if st.fail_challenge_with_mfa {
                                        (
                                            403,
                                            serde_json::json!({
                                                "error": {"code": "mfa_step_up_required"}
                                            }),
                                        )
                                    } else {
                                        (
                                            200,
                                            serde_json::json!({
                                                "version": 1,
                                                "challenge_id": CHALLENGE_ID,
                                                "nonce": "strict-challenge-nonce-2499",
                                                "audience": st.origin,
                                            }),
                                        )
                                    }
                                }
                                "/functions/v1/decapod-onboarding/device-enroll" => {
                                    st.enrolled_jkt = Some(claims.jkt);
                                    (
                                        200,
                                        serde_json::json!({
                                            "version": 1,
                                            "device_key_id": DEVICE_KEY_ID,
                                        }),
                                    )
                                }
                                "/functions/v1/decapod-onboarding/device-session" => {
                                    if claims.nonce.as_deref() != Some("server-session-nonce-2499")
                                    {
                                        st.nonce_challenges_issued += 1;
                                        extra_headers
                                            .push_str("DPoP-Nonce: server-session-nonce-2499\r\n");
                                        (
                                            401,
                                            serde_json::json!({
                                                "error": {"code": "use_dpop_nonce"}
                                            }),
                                        )
                                    } else if st.enrolled_jkt.as_deref()
                                        != Some(claims.jkt.as_str())
                                    {
                                        (
                                            404,
                                            serde_json::json!({
                                                "error": {"code": "device_key_not_found"}
                                            }),
                                        )
                                    } else {
                                        (
                                            200,
                                            serde_json::json!({
                                                "version": 1,
                                                "device_key_id": DEVICE_KEY_ID,
                                                "token_type": "DPoP",
                                                "access_token": "dpc_at_strict_fixture_2499",
                                                "refresh_token": "dpc_rt_strict_fixture_2499",
                                                "expires_in": 900,
                                            }),
                                        )
                                    }
                                }
                                "/functions/v1/decapod-onboarding/device-step-up" => (
                                    200,
                                    serde_json::json!({
                                        "version": 1,
                                        "status": "step_up_required",
                                    }),
                                ),
                                "/functions/v1/decapod-onboarding/device-revoke" => (
                                    200,
                                    serde_json::json!({
                                        "version": 1,
                                        "status": "revoked",
                                    }),
                                ),
                                _ => (404, serde_json::json!({"error": {"code": "not_found"}})),
                            }
                        }
                    }
                } else {
                    (
                        401,
                        serde_json::json!({"error": {"code": "dpop_proof_required"}}),
                    )
                };
                drop(st);

                let body_str = resp.to_string();
                let raw = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body_str}",
                    body_str.len()
                );
                let _ = stream.write_all(raw.as_bytes());
                let _ = stream.flush();
            }
        });

        let temp = tempfile::TempDir::new().expect("tempdir");
        let repo_root = temp.path().join("repo");
        let xdg_root = temp.path().join("xdg");
        std::fs::create_dir_all(&repo_root).expect("repo dir");
        std::fs::create_dir_all(&xdg_root).expect("xdg dir");
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(&repo_root)
                .status()
                .expect("git init")
                .success()
        );

        let _env_guard = StrictTestEnvGuard::set(&[
            ("XDG_DATA_HOME", Some(xdg_root.to_str().unwrap())),
            ("DECAPOD_CLOUD_KEYSTORE_POLICY", Some("file")),
            ("DECAPOD_CONTAINER_SIGNER_SOCKET", None),
            // Must NOT downgrade strict-proof origins to bearer-only.
            ("DECAPOD_CLOUD_AUTH_SCHEME", Some("bearer")),
        ]);

        let identity = RepositoryIdentity {
            owner: "DecapodLabs".to_string(),
            repository: "strict-proof-fixture".to_string(),
            canonical_name: REPO.to_string(),
            remote_url: "https://github.com/DecapodLabs/strict-proof-fixture.git".to_string(),
        };
        let cfg =
            memoria_core::data_handler::SupabaseRpcConfig::v1(&origin, "sb_publishable_fixture");
        let connector = memoria_core::data_handler::CloudConnector::with_config(cfg)
            .expect("connector")
            .with_strict_request_proof();
        assert!(connector.requires_request_proof());

        let store = SessionStore::for_project(&origin, REPO, &repo_root).expect("store");
        let mut guard = store.lock(LOCK_TIMEOUT).expect("lock");
        let human_session = Session {
            access_token: human_jwt.clone(),
            refresh_token: Some("refresh_2499".to_string()),
            expires_at: now() + 3600,
        };
        let seeded = SessionState {
            phase: Phase::Ready,
            session: Some(human_session.clone()),
            ..Default::default()
        };
        guard.replace(seeded).expect("seed session");

        // 1. Cold-start route_project passes strict DPoP preflight and does not write an unenrolled key.
        let control_connector = attach_account_request_proof_signer_for_guard(
            connector.clone(),
            &repo_root,
            &guard,
            &identity,
        )
        .expect("attach control signer");
        let routed = route_project(
            &control_connector,
            &guard,
            &human_session.access_token,
            &identity,
            false,
        )
        .expect("strict route_project must succeed");
        assert_eq!(routed.canonical_name, REPO);

        let key_store = crate::core::cloud_dpop::DeviceKeyStore::for_project(
            &origin,
            &routed.canonical_name,
            &repo_root,
        )
        .expect("key store");
        assert!(
            key_store.load().expect("load").is_none(),
            "route_project must not persist an unenrolled key"
        );

        // 2. Failed DeviceChallenge (MFA step-up) must pass strict DPoP preflight and leave key store clean.
        let mfa_err = resolve_operational_session(
            &connector,
            &mut guard,
            &repo_root,
            &human_session,
            &routed,
        );
        match mfa_err {
            Err(DecapodError::CloudAuth(diag)) => {
                assert_eq!(diag.status, CloudAuthStatus::MfaRequired);
            }
            other => panic!("expected MfaRequired from DeviceChallenge, got {other:?}"),
        }
        assert!(
            key_store.load().expect("load").is_none(),
            "failed DeviceChallenge must not persist an unenrolled key"
        );

        // 3. request_mfa_step_up passes strict DPoP preflight.
        let step_up = request_mfa_step_up(&connector, &human_jwt, &repo_root, &identity)
            .expect("strict request_mfa_step_up");
        assert_eq!(step_up["status"], "step_up_required");
        assert!(key_store.load().expect("load").is_none());

        // 4. DeviceRevoke via attach_account_request_proof_signer works with no local key and leaves zero key behind.
        let revoke_conn = attach_account_request_proof_signer(connector.clone(), &repo_root, REPO)
            .expect("attach revoke signer");
        let revoke_resp = revoke_conn
            .account_request(
                memoria_core::data_handler::AccountOperation::DeviceRevoke,
                &serde_json::json!({"version": 1, "project_id": REPO, "action": "revoke_all", "revoke_all": true}),
                &human_jwt,
                None,
            )
            .expect("strict device-revoke");
        assert_eq!(revoke_resp["status"], "revoked");
        assert!(key_store.load().expect("load").is_none());

        // 5. Complete cold-start DeviceChallenge -> DeviceEnroll -> DeviceSession (with nonce retry)
        //    under strict proof even when DECAPOD_CLOUD_AUTH_SCHEME=bearer is set.
        state.lock().unwrap().fail_challenge_with_mfa = false;
        let (_active_connector, active_session) = resolve_operational_session(
            &connector,
            &mut guard,
            &repo_root,
            &human_session,
            &routed,
        )
        .expect("strict cold-start enrollment + session exchange");
        assert_eq!(active_session.access_token, "dpc_at_strict_fixture_2499");
        let persisted = key_store
            .load()
            .expect("load persisted")
            .expect("enrolled key must be persisted after DeviceEnroll succeeds");
        assert_eq!(
            state.lock().unwrap().enrolled_jkt.as_deref(),
            Some(persisted.jkt.as_str())
        );

        let paths = state.lock().unwrap().verified_paths.clone();
        assert!(paths.iter().any(|p| p.ends_with("/account-status")));
        assert!(paths.iter().any(|p| p.ends_with("/device-challenge")));
        assert!(paths.iter().any(|p| p.ends_with("/device-enroll")));
        assert!(paths.iter().any(|p| p.ends_with("/device-session")));
        assert!(paths.iter().any(|p| p.ends_with("/device-step-up")));
        assert!(paths.iter().any(|p| p.ends_with("/device-revoke")));

        // 6. Non-strict connector receiving 404 device_key_not_found on /device-session
        //    must still fall through to enrollment instead of downgrading to bearer-only.
        assert!(state.lock().unwrap().nonce_challenges_issued >= 1);
        state.lock().unwrap().enrolled_jkt = None;
        state.lock().unwrap().require_dpop_on_account_ops = false;
        guard.clear_device_session().expect("clear sidecar");
        let non_strict = memoria_core::data_handler::CloudConnector::with_config(
            memoria_core::data_handler::SupabaseRpcConfig::v1(&origin, "sb_publishable_fixture"),
        )
        .expect("non-strict connector");
        assert!(!non_strict.requires_request_proof());
        unsafe {
            std::env::remove_var("DECAPOD_CLOUD_AUTH_SCHEME");
        }
        let (_re_conn, re_session) = resolve_operational_session(
            &non_strict,
            &mut guard,
            &repo_root,
            &human_session,
            &routed,
        )
        .expect("non-strict re-enrollment after 404 device_key_not_found");
        assert_eq!(re_session.access_token, "dpc_at_strict_fixture_2499");
        assert_eq!(
            state.lock().unwrap().enrolled_jkt.as_deref(),
            Some(persisted.jkt.as_str())
        );

        stop.store(true, Ordering::SeqCst);
        let _ = server_handle.join();
    }
}
