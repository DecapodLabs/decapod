//! Error types for Decapod operations.
//!
//! This module defines the canonical error type used throughout Decapod.
//! All subsystems return `Result<T, DecapodError>` for error handling.

use serde::Serialize;
use std::env;
use std::fmt;
use std::io;

/// Machine-readable outcomes for the provider-neutral cloud onboarding handoff.
/// These values are part of the CLI contract; credential material is never
/// represented here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAuthStatus {
    AuthRequired,
    Missing,
    OnboardingPending,
    /// The service requires account action; its reason is not inferred locally.
    ActionRequired,
    RegistrationRequired,
    ProviderLinkStepupRequired,
    PaymentRequired,
    PendingFulfillment,
    AdminApprovalRequired,
    OrganizationAlreadyEnrolled,
    /// A one-time request has an uncertain outcome and cannot be replayed.
    RestartRequired,
    /// A mutating cloud request failed after send with an uncertain outcome.
    OutcomeUnknown,
    Expired,
    RefreshFailed,
    Unauthorized,
    Revoked,
    DeviceRevoked,
    KeyLost,
    MfaRequired,
    PaymentPending,
    QuotaExceeded,
    OverageCapExhausted,
    EntitlementDenied,
    UnauthorizedIdentity,
    RepositoryDenied,
    Offline,
    ProviderUnavailable,
    ProviderDisabled,
    NonInteractive,
}

/// Portable, machine-readable Cloud failure classification shared across CLI
/// and RPC diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudFailureClass {
    ResourceLimit,
    AuthorizationDenied,
    AuthenticationRequired,
    ServiceUnavailable,
    Maintenance,
    RetryableRead,
    StateConflict,
    UnknownMutationOutcome,
}

impl CloudFailureClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ResourceLimit => "resource_limit",
            Self::AuthorizationDenied => "authorization_denied",
            Self::AuthenticationRequired => "authentication_required",
            Self::ServiceUnavailable => "service_unavailable",
            Self::Maintenance => "maintenance",
            Self::RetryableRead => "retryable_read",
            Self::StateConflict => "state_conflict",
            Self::UnknownMutationOutcome => "unknown_mutation_outcome",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudAuthErrorCode {
    MfaStepUpRequired,
    OutcomeUnknown,
    AdminRequired,
    OwnerRequired,
    ProviderQuarantined,
    QuarantinedProviderLink,
    CustodyConflict,
    OwnerProtected,
    MemberNotFound,
    InvitationExpired,
    InvitationNotFound,
    ProjectNotFound,
    SeatRevoked,
    BillingNotConfigured,
    BillingUnavailable,
    Conflict,
    NotFound,
    InvalidRequest,
    // dactyl-db 0.19.0 problem codes (#132, #133, #134, #136, #139, #140)
    UseDpopNonce,
    InvalidDpopProof,
    DpopAudMismatch,
    DpopReplay,
    DpopNonceMismatch,
    DpopClockSkew,
    DpopAthMismatch,
    DpopHtuMismatch,
    DpopHtmMismatch,
    DpopJktMismatch,
    InvalidBinding,
    DpopProofRequired,
    MissingDpopProof,
    StolenBearer,
    DeviceRevoked,
    DeviceKeyExpired,
    DeviceNotEnrolled,
    RefreshReuseDetected,
    ExpiredCredential,
    GrantRevoked,
    GrantExpired,
    ScopeDenied,
    RepoAccessDenied,
    PaidSeatRequired,
    SeatCapacityExceeded,
    OrganizationAlreadyEnrolled,
    AdminApprovalRequired,
    TenantUpgradeRequired,
    TenantUpgrading,
    TenantSuspended,
    TenantArchived,
    OrgRecoveryRequired,
    PolicyTemplateConflict,
    ProvenanceOriginMismatch,
    IdempotencyConflict,
    IdempotencyInProgress,
    VersionConflict,
    TransactionAborted,
    SignupRequired,
    RepositoryCapacityExhausted,
    RepositoryReservationExhausted,
    ReservationAvailableForBinding,
    RepositoryNotApproved,
    SeatAvailableForAssignment,
    RepositoryAccessDenied,
    ResourceLimit,
    ServiceUnavailable,
    Maintenance,
    RateLimited,
    RetryableRead,
    OverageNotEnabled,
    PaidOveragesDisabled,
    PaymentPending,
    BillingBindingRequired,
    LiveSaleDisabled,
    // dactyl-db 0.26.0 portable relation, cursor, snapshot, and reference codes (#166, #168)
    CapabilityUnsupported,
    StaleCursor,
    CursorExpired,
    CursorVersionMismatch,
    CursorScopeMismatch,
    SnapshotChanged,
    SnapshotStale,
    GenerationMismatch,
    ReferenceNotFound,
    ReferenceRedacted,
    ReferenceExpired,
    ReferenceDigestMismatch,
    // Full-payload, session-bound DPoP request-integrity codes (#2041, Dactyl #167)
    DeviceProofRequired,
    DpopBodyMismatch,
    DpopTargetMismatch,
    DpopRequestIntegrityMismatch,
    DpopRequestIntegrityRequired,
    InvalidRequestIntegrity,
    DpopOriginMismatch,
    DpopScopeMismatch,
    DpopSessionBindingRequired,
}

impl CloudAuthErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MfaStepUpRequired => "mfa_step_up_required",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::AdminRequired => "admin_required",
            Self::OwnerRequired => "owner_required",
            Self::ProviderQuarantined => "provider_quarantined",
            Self::QuarantinedProviderLink => "quarantined_provider_link",
            Self::CustodyConflict => "custody_conflict",
            Self::OwnerProtected => "owner_protected",
            Self::MemberNotFound => "member_not_found",
            Self::InvitationExpired => "invitation_expired",
            Self::InvitationNotFound => "invitation_not_found",
            Self::ProjectNotFound => "project_not_found",
            Self::SeatRevoked => "seat_revoked",
            Self::BillingNotConfigured => "billing_not_configured",
            Self::BillingUnavailable => "billing_unavailable",
            Self::Conflict => "conflict",
            Self::NotFound => "not_found",
            Self::InvalidRequest => "invalid_request",
            Self::UseDpopNonce => "use_dpop_nonce",
            Self::InvalidDpopProof => "invalid_dpop_proof",
            Self::DpopAudMismatch => "dpop_aud_mismatch",
            Self::DpopReplay => "dpop_replay",
            Self::DpopNonceMismatch => "dpop_nonce_mismatch",
            Self::DpopClockSkew => "dpop_clock_skew",
            Self::DpopAthMismatch => "dpop_ath_mismatch",
            Self::DpopHtuMismatch => "dpop_htu_mismatch",
            Self::DpopHtmMismatch => "dpop_htm_mismatch",
            Self::DpopJktMismatch => "dpop_jkt_mismatch",
            Self::InvalidBinding => "invalid_binding",
            Self::DpopProofRequired => "dpop_proof_required",
            Self::MissingDpopProof => "missing_dpop_proof",
            Self::StolenBearer => "stolen_bearer",
            Self::DeviceRevoked => "device_revoked",
            Self::DeviceKeyExpired => "device_key_expired",
            Self::DeviceNotEnrolled => "device_not_enrolled",
            Self::RefreshReuseDetected => "refresh_reuse_detected",
            Self::ExpiredCredential => "expired_credential",
            Self::GrantRevoked => "grant_revoked",
            Self::GrantExpired => "grant_expired",
            Self::ScopeDenied => "scope_denied",
            Self::RepoAccessDenied => "repo_access_denied",
            Self::PaidSeatRequired => "paid_seat_required",
            Self::SeatCapacityExceeded => "seat_capacity_exceeded",
            Self::OrganizationAlreadyEnrolled => "organization_already_enrolled",
            Self::AdminApprovalRequired => "admin_approval_required",
            Self::TenantUpgradeRequired => "tenant_upgrade_required",
            Self::TenantUpgrading => "tenant_upgrading",
            Self::TenantSuspended => "tenant_suspended",
            Self::TenantArchived => "tenant_archived",
            Self::OrgRecoveryRequired => "org_recovery_required",
            Self::PolicyTemplateConflict => "policy_template_conflict",
            Self::ProvenanceOriginMismatch => "provenance_origin_mismatch",
            Self::IdempotencyConflict => "idempotency_conflict",
            Self::IdempotencyInProgress => "idempotency_in_progress",
            Self::VersionConflict => "version_conflict",
            Self::TransactionAborted => "transaction_aborted",
            Self::SignupRequired => "signup_required",
            Self::RepositoryCapacityExhausted => "repository_capacity_exhausted",
            Self::RepositoryReservationExhausted => "repository_reservation_exhausted",
            Self::ReservationAvailableForBinding => "reservation_available_for_binding",
            Self::RepositoryNotApproved => "repository_not_approved",
            Self::SeatAvailableForAssignment => "seat_available_for_assignment",
            Self::RepositoryAccessDenied => "repository_access_denied",
            Self::ResourceLimit => "resource_limit",
            Self::ServiceUnavailable => "service_unavailable",
            Self::Maintenance => "maintenance",
            Self::RateLimited => "rate_limited",
            Self::RetryableRead => "retryable_read",
            Self::OverageNotEnabled => "overage_not_enabled",
            Self::PaidOveragesDisabled => "paid_overages_disabled",
            Self::PaymentPending => "payment_pending",
            Self::BillingBindingRequired => "billing_binding_required",
            Self::LiveSaleDisabled => "live_sale_disabled",
            Self::CapabilityUnsupported => "capability_unsupported",
            Self::StaleCursor => "stale_cursor",
            Self::CursorExpired => "cursor_expired",
            Self::CursorVersionMismatch => "cursor_version_mismatch",
            Self::CursorScopeMismatch => "cursor_scope_mismatch",
            Self::SnapshotChanged => "snapshot_changed",
            Self::SnapshotStale => "snapshot_stale",
            Self::GenerationMismatch => "generation_mismatch",
            Self::ReferenceNotFound => "reference_not_found",
            Self::ReferenceRedacted => "reference_redacted",
            Self::ReferenceExpired => "reference_expired",
            Self::ReferenceDigestMismatch => "reference_digest_mismatch",
            Self::DeviceProofRequired => "device_proof_required",
            Self::DpopBodyMismatch => "dpop_body_mismatch",
            Self::DpopTargetMismatch => "dpop_target_mismatch",
            Self::DpopRequestIntegrityMismatch => "dpop_request_integrity_mismatch",
            Self::DpopRequestIntegrityRequired => "dpop_request_integrity_required",
            Self::InvalidRequestIntegrity => "invalid_request_integrity",
            Self::DpopOriginMismatch => "dpop_origin_mismatch",
            Self::DpopScopeMismatch => "dpop_scope_mismatch",
            Self::DpopSessionBindingRequired => "dpop_session_binding_required",
        }
    }

    pub fn from_code_str(code: &str) -> Option<Self> {
        match code {
            "mfa_step_up_required" => Some(Self::MfaStepUpRequired),
            "outcome_unknown" => Some(Self::OutcomeUnknown),
            "admin_required" => Some(Self::AdminRequired),
            "owner_required" => Some(Self::OwnerRequired),
            "provider_quarantined" => Some(Self::ProviderQuarantined),
            "quarantined_provider_link" => Some(Self::QuarantinedProviderLink),
            "custody_conflict" => Some(Self::CustodyConflict),
            "owner_protected" => Some(Self::OwnerProtected),
            "member_not_found" => Some(Self::MemberNotFound),
            "invitation_expired" => Some(Self::InvitationExpired),
            "invitation_not_found" => Some(Self::InvitationNotFound),
            "project_not_found" => Some(Self::ProjectNotFound),
            "seat_revoked" => Some(Self::SeatRevoked),
            "billing_not_configured" => Some(Self::BillingNotConfigured),
            "billing_unavailable" => Some(Self::BillingUnavailable),
            "conflict" => Some(Self::Conflict),
            "not_found" => Some(Self::NotFound),
            "invalid_request" => Some(Self::InvalidRequest),
            "use_dpop_nonce" => Some(Self::UseDpopNonce),
            "invalid_dpop_proof" => Some(Self::InvalidDpopProof),
            "dpop_aud_mismatch" => Some(Self::DpopAudMismatch),
            "dpop_replay" => Some(Self::DpopReplay),
            "dpop_nonce_mismatch" => Some(Self::DpopNonceMismatch),
            "dpop_clock_skew" => Some(Self::DpopClockSkew),
            "dpop_ath_mismatch" => Some(Self::DpopAthMismatch),
            "dpop_htu_mismatch" => Some(Self::DpopHtuMismatch),
            "dpop_htm_mismatch" => Some(Self::DpopHtmMismatch),
            "dpop_jkt_mismatch" => Some(Self::DpopJktMismatch),
            "invalid_binding" => Some(Self::InvalidBinding),
            "dpop_proof_required" => Some(Self::DpopProofRequired),
            "missing_dpop_proof" => Some(Self::MissingDpopProof),
            "stolen_bearer" => Some(Self::StolenBearer),
            "device_revoked" => Some(Self::DeviceRevoked),
            "device_key_expired" => Some(Self::DeviceKeyExpired),
            "device_not_enrolled" => Some(Self::DeviceNotEnrolled),
            "refresh_reuse_detected" => Some(Self::RefreshReuseDetected),
            "expired_credential" => Some(Self::ExpiredCredential),
            "grant_revoked" => Some(Self::GrantRevoked),
            "grant_expired" => Some(Self::GrantExpired),
            "scope_denied" => Some(Self::ScopeDenied),
            "repo_access_denied" => Some(Self::RepoAccessDenied),
            "paid_seat_required" => Some(Self::PaidSeatRequired),
            "seat_capacity_exceeded" => Some(Self::SeatCapacityExceeded),
            "organization_already_enrolled" => Some(Self::OrganizationAlreadyEnrolled),
            "admin_approval_required" => Some(Self::AdminApprovalRequired),
            "tenant_upgrade_required" => Some(Self::TenantUpgradeRequired),
            "tenant_upgrading" => Some(Self::TenantUpgrading),
            "tenant_suspended" => Some(Self::TenantSuspended),
            "tenant_archived" => Some(Self::TenantArchived),
            "org_recovery_required" => Some(Self::OrgRecoveryRequired),
            "policy_template_conflict" => Some(Self::PolicyTemplateConflict),
            "provenance_origin_mismatch" => Some(Self::ProvenanceOriginMismatch),
            "idempotency_conflict" => Some(Self::IdempotencyConflict),
            "idempotency_in_progress" => Some(Self::IdempotencyInProgress),
            "version_conflict" => Some(Self::VersionConflict),
            "transaction_aborted" => Some(Self::TransactionAborted),
            "signup_required" => Some(Self::SignupRequired),
            "repository_capacity_exhausted" => Some(Self::RepositoryCapacityExhausted),
            "repository_reservation_exhausted" => Some(Self::RepositoryReservationExhausted),
            "reservation_available_for_binding" => Some(Self::ReservationAvailableForBinding),
            "repository_not_approved" => Some(Self::RepositoryNotApproved),
            "seat_available_for_assignment" => Some(Self::SeatAvailableForAssignment),
            "repository_access_denied" => Some(Self::RepositoryAccessDenied),
            "resource_limit" => Some(Self::ResourceLimit),
            "service_unavailable" => Some(Self::ServiceUnavailable),
            "maintenance" => Some(Self::Maintenance),
            "rate_limited" => Some(Self::RateLimited),
            "retryable_read" => Some(Self::RetryableRead),
            "overage_not_enabled" => Some(Self::OverageNotEnabled),
            "paid_overages_disabled" => Some(Self::PaidOveragesDisabled),
            "payment_pending" => Some(Self::PaymentPending),
            "billing_binding_required" => Some(Self::BillingBindingRequired),
            "live_sale_disabled" => Some(Self::LiveSaleDisabled),
            "capability_unsupported" => Some(Self::CapabilityUnsupported),
            "stale_cursor" => Some(Self::StaleCursor),
            "cursor_expired" => Some(Self::CursorExpired),
            "cursor_version_mismatch" => Some(Self::CursorVersionMismatch),
            "cursor_scope_mismatch" => Some(Self::CursorScopeMismatch),
            "snapshot_changed" => Some(Self::SnapshotChanged),
            "snapshot_stale" => Some(Self::SnapshotStale),
            "generation_mismatch" => Some(Self::GenerationMismatch),
            "reference_not_found" => Some(Self::ReferenceNotFound),
            "reference_redacted" => Some(Self::ReferenceRedacted),
            "reference_expired" => Some(Self::ReferenceExpired),
            "reference_digest_mismatch" => Some(Self::ReferenceDigestMismatch),
            "device_proof_required" => Some(Self::DeviceProofRequired),
            "dpop_body_mismatch" => Some(Self::DpopBodyMismatch),
            "dpop_target_mismatch" => Some(Self::DpopTargetMismatch),
            "dpop_request_integrity_mismatch" => Some(Self::DpopRequestIntegrityMismatch),
            "dpop_request_integrity_required" => Some(Self::DpopRequestIntegrityRequired),
            "invalid_request_integrity" => Some(Self::InvalidRequestIntegrity),
            "dpop_origin_mismatch" => Some(Self::DpopOriginMismatch),
            "dpop_scope_mismatch" => Some(Self::DpopScopeMismatch),
            "dpop_session_binding_required" => Some(Self::DpopSessionBindingRequired),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudAuthDiagnostic {
    pub schema_version: &'static str,
    pub status: CloudAuthStatus,
    pub message: String,
    pub next_action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enrollment_url: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_url: Option<Box<str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<CloudAuthErrorCode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<CloudFailureClass>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<std::num::NonZeroU16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Box<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readback_required: Option<bool>,
}

impl CloudAuthDiagnostic {
    pub fn new(
        status: CloudAuthStatus,
        message: impl Into<String>,
        next_action: impl Into<String>,
    ) -> Self {
        Self {
            schema_version: "decapod.cloud.auth.v1",
            status,
            message: message.into(),
            next_action: next_action.into(),
            authorization_url: None,
            enrollment_url: None,
            purchase_url: None,
            error_code: None,
            failure_class: None,
            retry_after_seconds: None,
            request_id: None,
            readback_required: None,
        }
    }

    pub fn with_authorization_url(mut self, url: impl Into<String>) -> Self {
        self.authorization_url = Some(url.into().into_boxed_str());
        self
    }

    pub fn with_enrollment_url(mut self, url: impl Into<String>) -> Self {
        self.enrollment_url = Some(url.into().into_boxed_str());
        self
    }

    pub fn with_purchase_url(mut self, url: impl Into<String>) -> Self {
        self.purchase_url = Some(url.into().into_boxed_str());
        self
    }

    pub fn with_error_code(mut self, code: CloudAuthErrorCode) -> Self {
        self.error_code = Some(code);
        self
    }

    pub fn with_failure_class(mut self, class: CloudFailureClass) -> Self {
        self.failure_class = Some(class);
        if class == CloudFailureClass::UnknownMutationOutcome {
            self.readback_required = Some(true);
        }
        self
    }

    pub fn with_retry_after_seconds(mut self, seconds: u64) -> Self {
        if seconds > 0 {
            let clamped = seconds.clamp(1, dactyl_db::MAX_RETRY_AFTER_SECONDS) as u16;
            self.retry_after_seconds = std::num::NonZeroU16::new(clamped);
        }
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        let raw = request_id.into();
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && trimmed.len() <= 128
            && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            self.request_id = Some(Box::new(trimmed.to_owned()));
        }
        self
    }

    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.retry_after_seconds.map(|v| u64::from(v.get()))
    }

    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref().map(String::as_str)
    }

    pub fn with_readback_required(mut self, required: bool) -> Self {
        self.readback_required = Some(required);
        self
    }

    pub fn error_code_str(&self) -> Option<&'static str> {
        self.error_code.map(CloudAuthErrorCode::as_str)
    }

    pub fn effective_failure_class(&self) -> CloudFailureClass {
        if let Some(class) = self.failure_class {
            return class;
        }
        if let Some(code) = self.error_code {
            match code {
                CloudAuthErrorCode::OutcomeUnknown | CloudAuthErrorCode::IdempotencyInProgress => {
                    return CloudFailureClass::UnknownMutationOutcome;
                }
                CloudAuthErrorCode::ResourceLimit
                | CloudAuthErrorCode::SeatCapacityExceeded
                | CloudAuthErrorCode::RepositoryCapacityExhausted
                | CloudAuthErrorCode::RepositoryReservationExhausted => {
                    return CloudFailureClass::ResourceLimit;
                }
                CloudAuthErrorCode::Maintenance => {
                    return CloudFailureClass::Maintenance;
                }
                CloudAuthErrorCode::RetryableRead => {
                    return CloudFailureClass::RetryableRead;
                }
                CloudAuthErrorCode::ServiceUnavailable
                | CloudAuthErrorCode::RateLimited
                | CloudAuthErrorCode::BillingUnavailable
                | CloudAuthErrorCode::TransactionAborted => {
                    return CloudFailureClass::ServiceUnavailable;
                }
                CloudAuthErrorCode::Conflict
                | CloudAuthErrorCode::CustodyConflict
                | CloudAuthErrorCode::VersionConflict
                | CloudAuthErrorCode::PolicyTemplateConflict
                | CloudAuthErrorCode::IdempotencyConflict
                | CloudAuthErrorCode::StaleCursor
                | CloudAuthErrorCode::CursorExpired
                | CloudAuthErrorCode::CursorVersionMismatch
                | CloudAuthErrorCode::SnapshotChanged
                | CloudAuthErrorCode::SnapshotStale
                | CloudAuthErrorCode::GenerationMismatch
                | CloudAuthErrorCode::ReferenceNotFound
                | CloudAuthErrorCode::ReferenceExpired
                | CloudAuthErrorCode::ReferenceDigestMismatch => {
                    return CloudFailureClass::StateConflict;
                }
                CloudAuthErrorCode::MfaStepUpRequired
                | CloudAuthErrorCode::DeviceRevoked
                | CloudAuthErrorCode::DeviceKeyExpired
                | CloudAuthErrorCode::DeviceNotEnrolled
                | CloudAuthErrorCode::RefreshReuseDetected
                | CloudAuthErrorCode::ExpiredCredential
                | CloudAuthErrorCode::InvalidDpopProof
                | CloudAuthErrorCode::UseDpopNonce
                | CloudAuthErrorCode::DpopReplay
                | CloudAuthErrorCode::DpopNonceMismatch
                | CloudAuthErrorCode::DpopClockSkew
                | CloudAuthErrorCode::DpopAthMismatch
                | CloudAuthErrorCode::DpopHtuMismatch
                | CloudAuthErrorCode::DpopHtmMismatch
                | CloudAuthErrorCode::DpopJktMismatch
                | CloudAuthErrorCode::DpopAudMismatch
                | CloudAuthErrorCode::InvalidBinding
                | CloudAuthErrorCode::DpopProofRequired
                | CloudAuthErrorCode::MissingDpopProof
                | CloudAuthErrorCode::StolenBearer => {
                    return CloudFailureClass::AuthenticationRequired;
                }
                CloudAuthErrorCode::AdminRequired
                | CloudAuthErrorCode::OwnerRequired
                | CloudAuthErrorCode::OwnerProtected
                | CloudAuthErrorCode::SeatRevoked
                | CloudAuthErrorCode::GrantRevoked
                | CloudAuthErrorCode::GrantExpired
                | CloudAuthErrorCode::ScopeDenied
                | CloudAuthErrorCode::RepoAccessDenied
                | CloudAuthErrorCode::PaidSeatRequired
                | CloudAuthErrorCode::OrganizationAlreadyEnrolled
                | CloudAuthErrorCode::AdminApprovalRequired
                | CloudAuthErrorCode::TenantSuspended
                | CloudAuthErrorCode::TenantArchived
                | CloudAuthErrorCode::SignupRequired
                | CloudAuthErrorCode::RepositoryNotApproved
                | CloudAuthErrorCode::SeatAvailableForAssignment
                | CloudAuthErrorCode::RepositoryAccessDenied
                | CloudAuthErrorCode::CapabilityUnsupported
                | CloudAuthErrorCode::CursorScopeMismatch
                | CloudAuthErrorCode::ReferenceRedacted => {
                    return CloudFailureClass::AuthorizationDenied;
                }
                _ => {}
            }
        }
        match self.status {
            CloudAuthStatus::OutcomeUnknown | CloudAuthStatus::RestartRequired => {
                CloudFailureClass::UnknownMutationOutcome
            }
            CloudAuthStatus::QuotaExceeded | CloudAuthStatus::OverageCapExhausted => {
                CloudFailureClass::ResourceLimit
            }
            CloudAuthStatus::AuthRequired
            | CloudAuthStatus::Missing
            | CloudAuthStatus::Expired
            | CloudAuthStatus::RefreshFailed
            | CloudAuthStatus::Revoked
            | CloudAuthStatus::DeviceRevoked
            | CloudAuthStatus::KeyLost
            | CloudAuthStatus::MfaRequired
            | CloudAuthStatus::UnauthorizedIdentity
            | CloudAuthStatus::RegistrationRequired
            | CloudAuthStatus::ProviderLinkStepupRequired => {
                CloudFailureClass::AuthenticationRequired
            }
            CloudAuthStatus::Unauthorized
            | CloudAuthStatus::RepositoryDenied
            | CloudAuthStatus::EntitlementDenied
            | CloudAuthStatus::AdminApprovalRequired
            | CloudAuthStatus::PaymentRequired
            | CloudAuthStatus::PaymentPending
            | CloudAuthStatus::PendingFulfillment
            | CloudAuthStatus::OrganizationAlreadyEnrolled
            | CloudAuthStatus::ProviderDisabled
            | CloudAuthStatus::ActionRequired
            | CloudAuthStatus::NonInteractive => CloudFailureClass::AuthorizationDenied,
            CloudAuthStatus::Offline
            | CloudAuthStatus::ProviderUnavailable
            | CloudAuthStatus::OnboardingPending => CloudFailureClass::ServiceUnavailable,
        }
    }

    pub fn with_resolved_failure_class(mut self) -> Self {
        let class = self.effective_failure_class();
        self.failure_class = Some(class);
        if class == CloudFailureClass::UnknownMutationOutcome && self.readback_required.is_none() {
            self.readback_required = Some(true);
        }
        self
    }

    /// Return a sanitized copy with any accidental TOTP setup keys, QR payloads,
    /// one-time codes, session tokens, or refresh material removed or redacted.
    pub fn sanitized(self) -> Self {
        crate::core::cloud_mfa::sanitize_diagnostic(self)
    }
}

/// Backend-neutral classification for failures that may cross the storage
/// boundary. Dactyl supplies physical errors; Decapod retains retry,
/// validation, and governance policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageFailureKind {
    Contention,
    Io,
    Corrupt,
    Constraint,
    Query,
    Value,
    Capability,
    Unknown,
}

impl StorageFailureKind {
    /// Whether Decapod may retry the operation under its bounded policy.
    pub fn is_retryable(self) -> bool {
        matches!(self, Self::Contention | Self::Io)
    }

    pub fn is_contention(self) -> bool {
        self == Self::Contention
    }
}

/// Canonical error type for all Decapod operations.
/// Phase where a Cloud shared-resource claim refusal was detected (#2067).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudResourceContentionPhase {
    Preflight,
    CommitRace,
}

/// Typed Cloud shared-resource refusal codes preserved end-to-end (#2067).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudResourceContentionCode {
    ResourceOccupied,
    InvalidResourceScope,
}

impl CloudResourceContentionCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ResourceOccupied => "resource_occupied",
            Self::InvalidResourceScope => "invalid_resource_scope",
        }
    }
}

/// Structured, secret-free, redacted refusal emitted by `todo claim` when a
/// hosted Cloud task's shared resource scope is occupied or malformed (#2067).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudResourceContentionDiagnostic {
    pub schema_version: &'static str,
    pub cmd: &'static str,
    pub status: &'static str,
    pub backend: &'static str,
    pub mode: &'static str,
    pub conflict_class: &'static str,
    pub error_code: CloudResourceContentionCode,
    pub phase: CloudResourceContentionPhase,
    pub blocking: bool,
    pub authority_granted: bool,
    pub local_fallback: bool,
    pub task_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocking_task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    pub message: String,
}

impl CloudResourceContentionDiagnostic {
    pub const SCHEMA_VERSION: &'static str = "decapod.cloud-resource-contention.v1";

    pub fn resource_occupied(
        task_id: impl Into<String>,
        resource: Option<String>,
        blocking_task_id: Option<String>,
        holder: Option<String>,
        phase: CloudResourceContentionPhase,
    ) -> Self {
        let task_id = task_id.into();
        let message = match (&resource, &blocking_task_id, &holder) {
            (Some(res), Some(blocking), Some(holder)) => format!(
                "SHARED_RESOURCE_OCCUPIED: task '{task_id}' requires shared resource '{res}', which is exclusively reserved by active hosted task '{blocking}' (holder '{holder}')"
            ),
            (Some(res), _, _) => format!(
                "SHARED_RESOURCE_OCCUPIED: task '{task_id}' requires shared resource '{res}', which is exclusively reserved by another active hosted task"
            ),
            _ => format!(
                "SHARED_RESOURCE_OCCUPIED: task '{task_id}' requires a shared resource that is exclusively reserved by another active hosted task"
            ),
        };
        Self {
            schema_version: Self::SCHEMA_VERSION,
            cmd: "todo.claim",
            status: "conflict",
            backend: "dactyl",
            mode: "exclusive",
            conflict_class: "shared_resource",
            error_code: CloudResourceContentionCode::ResourceOccupied,
            phase,
            blocking: true,
            authority_granted: false,
            local_fallback: false,
            task_id,
            resource,
            blocking_task_id,
            holder,
            message,
        }
    }

    pub fn invalid_resource_scope(
        task_id: impl Into<String>,
        phase: CloudResourceContentionPhase,
    ) -> Self {
        let task_id = task_id.into();
        let message = format!(
            "CLOUD_RESOURCE_SCOPE_INVALID: task '{task_id}' declares a malformed shared resource scope; expected non-empty 'resource:<name>' tokens without control characters"
        );
        Self {
            schema_version: Self::SCHEMA_VERSION,
            cmd: "todo.claim",
            status: "invalid_request",
            backend: "dactyl",
            mode: "exclusive",
            conflict_class: "shared_resource",
            error_code: CloudResourceContentionCode::InvalidResourceScope,
            phase,
            blocking: true,
            authority_granted: false,
            local_fallback: false,
            task_id,
            resource: None,
            blocking_task_id: None,
            holder: None,
            message,
        }
    }
}

impl fmt::Display for CloudResourceContentionDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

#[derive(Debug)]
pub enum DecapodError {
    /// A read-only diagnostic already emitted its structured result.
    DiagnosticExit(i32),
    /// Application storage error normalized by the Dactyl facade.
    StorageError(crate::core::db::Error),
    /// Dactyl physical storage error, normalized at the Decapod boundary.
    DactylError(dactyl_db::DactylError),
    /// I/O error (auto-converts from `std::io::Error`)
    IoError(io::Error),
    /// Database initialization failure
    DatabaseInitializationError(String),
    /// Path resolution or validation error
    PathError(String),
    /// Environment variable error (auto-converts from `std::env::VarError`)
    EnvVarError(env::VarError),
    /// Validation harness failure (proof gate, schema check, etc.)
    ValidationError(String),
    /// An explicit policy gate refusal before entering a mutation.
    PolicyDenied(String),
    /// The command established that its requested mutation did not run.
    MutationRejectedBeforeWrite(String),
    /// Resource not found (missing file, task, claim, etc.)
    NotFound(String),
    /// Feature not yet implemented
    NotImplemented(String),
    /// Configuration error (config.toml parsing, etc.)
    Config(String),
    /// Context pack/archive error
    ContextPackError(String),
    /// Session token error (not found, invalid, expired, etc.)
    SessionError(String),
    /// A safe, actionable cloud authentication handoff result.
    CloudAuth(CloudAuthDiagnostic),
    /// Non-secret cloud mutation outcome and exact retry identity.
    CloudTodo(crate::core::cloud_todo_operation::Diagnostic),
    /// Typed cloud shared-resource contention or malformed resource-scope refusal (#2067).
    CloudResourceContention(Box<CloudResourceContentionDiagnostic>),
}

impl fmt::Display for DecapodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DiagnosticExit(code) => write!(
                f,
                "Workspace diagnostic returned status {code}; see its report"
            ),
            Self::StorageError(e) => write!(f, "storage error: {e}"),
            Self::DactylError(e) => write!(f, "Dactyl error: {e}"),
            Self::IoError(e) => {
                if e.kind() == std::io::ErrorKind::InvalidInput && e.to_string().contains("SUN_LEN")
                {
                    write!(
                        f,
                        "broker path workspace unavailable in this environment (socket path limitation)"
                    )
                } else {
                    write!(f, "I/O error: {e}")
                }
            }
            Self::DatabaseInitializationError(s) => write!(f, "Failed to initialize database: {s}"),
            Self::PathError(s) => write!(f, "Path error: {s}"),
            Self::EnvVarError(e) => write!(f, "Environment variable error: {e}"),
            Self::ValidationError(s) => {
                if let Some(msg) = s.strip_prefix("NEEDS_HUMAN_INPUT: ") {
                    write!(f, "context: NEEDS_HUMAN_INPUT: {msg}")
                } else if s.starts_with("NEEDS_HUMAN_INPUT") {
                    write!(f, "context: NEEDS_HUMAN_INPUT: execution needs human input")
                } else {
                    write!(f, "Validation error: {s}")
                }
            }
            Self::PolicyDenied(s) | Self::MutationRejectedBeforeWrite(s) => {
                write!(f, "Validation error: {s}")
            }
            Self::NotFound(s) => write!(f, "Not found: {s}"),
            Self::NotImplemented(s) => write!(f, "Not implemented: {s}"),
            Self::Config(s) => write!(f, "Configuration error: {s}"),
            Self::ContextPackError(s) => write!(f, "Context pack error: {s}"),
            Self::SessionError(s) => write!(f, "Session error: {s}"),
            Self::CloudTodo(diagnostic) => write!(f, "{diagnostic}"),
            Self::CloudResourceContention(diagnostic) => write!(f, "{diagnostic}"),
            Self::CloudAuth(diagnostic) => {
                let diagnostic = diagnostic.clone().sanitized();
                write!(
                    f,
                    "Darkmatter authentication {:?}: {}",
                    diagnostic.status, diagnostic.message
                )?;
                if let Some(url) = &diagnostic.authorization_url {
                    write!(f, "; sign in: {url}")?;
                }
                if let Some(url) = &diagnostic.enrollment_url {
                    write!(f, "; enroll: {url}")?;
                }
                if let Some(url) = &diagnostic.purchase_url {
                    write!(f, "; purchase: {url}")?;
                }
                if let Some(seconds) = diagnostic.retry_after_seconds {
                    write!(f, "; retry after: {seconds}s")?;
                }
                if let Some(request_id) = &diagnostic.request_id {
                    write!(f, "; request id: {request_id}")?;
                }
                if diagnostic.readback_required == Some(true) {
                    write!(f, "; authoritative readback required")?;
                }
                write!(f, "; next action: {}", diagnostic.next_action)
            }
        }
    }
}

impl std::error::Error for DecapodError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::StorageError(e) => Some(e),
            Self::DactylError(e) => Some(e),
            Self::IoError(e) => Some(e),
            Self::EnvVarError(e) => Some(e),
            _ => None,
        }
    }
}

impl From<crate::core::db::Error> for DecapodError {
    fn from(e: crate::core::db::Error) -> Self {
        Self::StorageError(e)
    }
}

impl From<dactyl_db::DactylError> for DecapodError {
    fn from(e: dactyl_db::DactylError) -> Self {
        Self::DactylError(e)
    }
}

impl From<io::Error> for DecapodError {
    fn from(e: io::Error) -> Self {
        Self::IoError(e)
    }
}

impl From<env::VarError> for DecapodError {
    fn from(e: env::VarError) -> Self {
        Self::EnvVarError(e)
    }
}
impl DecapodError {
    /// Construct a typed, actionable `REVISION_CONFLICT` error carrying
    /// `(resource_id, expected_revision, observed_revision)` when an
    /// observation-bound conditional mutation detects a revision mismatch (#2126).
    pub fn revision_conflict(
        resource_id: impl fmt::Display,
        expected_revision: impl fmt::Display,
        observed_revision: impl fmt::Display,
        recovery_hint: &str,
    ) -> Self {
        Self::ValidationError(format!(
            "REVISION_CONFLICT: resource_id={resource_id} expected_revision={expected_revision} observed_revision={observed_revision}; {recovery_hint}"
        ))
    }

    /// Parse structured `(resource_id, expected_revision, observed_revision)` details
    /// from a `REVISION_CONFLICT:` message for RPC error envelopes (#2126).
    pub fn parse_revision_conflict_details(message: &str) -> Option<serde_json::Value> {
        let rest = message
            .strip_prefix("Validation error: ")
            .unwrap_or(message)
            .strip_prefix("REVISION_CONFLICT:")?
            .trim();
        let header = rest.split(';').next().unwrap_or(rest).trim();
        let mut resource_id: Option<&str> = None;
        let mut expected_raw: Option<&str> = None;
        let mut observed_raw: Option<&str> = None;
        for token in header.split_whitespace() {
            if let Some(v) = token.strip_prefix("resource_id=") {
                resource_id = Some(v);
            } else if let Some(v) = token.strip_prefix("expected_revision=") {
                expected_raw = Some(v);
            } else if let Some(v) = token.strip_prefix("observed_revision=") {
                observed_raw = Some(v);
            }
        }
        let resource_id = resource_id?;
        let parse_rev = |raw: &str| -> serde_json::Value {
            if let Ok(n) = raw.parse::<i64>() {
                serde_json::json!(n)
            } else {
                serde_json::json!(raw)
            }
        };
        Some(serde_json::json!({
            "resource_id": resource_id,
            "expected_revision": expected_raw.map(parse_rev).unwrap_or(serde_json::Value::Null),
            "observed_revision": observed_raw.map(parse_rev).unwrap_or(serde_json::Value::Null),
        }))
    }

    /// Classify storage failures without requiring callers to know the active
    /// backend. This is the application-side seam that dactyl can implement
    /// against later.
    pub fn storage_failure_kind(&self) -> StorageFailureKind {
        match self {
            Self::StorageError(err) => classify_storage_error(err),
            Self::DactylError(err) => classify_dactyl_error(err),
            Self::IoError(err)
                if err
                    .to_string()
                    .to_ascii_lowercase()
                    .contains("disk i/o error") =>
            {
                StorageFailureKind::Io
            }
            Self::IoError(_) => StorageFailureKind::Unknown,
            Self::ValidationError(message) => classify_storage_message(message),
            _ => StorageFailureKind::Unknown,
        }
    }
}

fn classify_dactyl_error(err: &dactyl_db::DactylError) -> StorageFailureKind {
    use dactyl_db::AdapterErrorKind;

    match err {
        dactyl_db::DactylError::Adapter { kind, .. } => match kind {
            AdapterErrorKind::Busy | AdapterErrorKind::Locked | AdapterErrorKind::Timeout => {
                StorageFailureKind::Contention
            }
            AdapterErrorKind::Storage
            | AdapterErrorKind::Transport
            | AdapterErrorKind::Unavailable => StorageFailureKind::Io,
            AdapterErrorKind::Corrupt => StorageFailureKind::Corrupt,
            AdapterErrorKind::Constraint
            | AdapterErrorKind::Conflict
            | AdapterErrorKind::VersionConflict
            | AdapterErrorKind::IdempotencyConflict
            | AdapterErrorKind::IdempotencyInProgress => StorageFailureKind::Constraint,
            AdapterErrorKind::Capability | AdapterErrorKind::ReadOnly => {
                StorageFailureKind::Capability
            }
            AdapterErrorKind::Value => StorageFailureKind::Value,
            AdapterErrorKind::Query | AdapterErrorKind::InvalidOperation => {
                StorageFailureKind::Query
            }
            AdapterErrorKind::TransactionAborted => StorageFailureKind::Query,
            AdapterErrorKind::Authentication
            | AdapterErrorKind::Authorization
            | AdapterErrorKind::RateLimited
            | AdapterErrorKind::Quota
            | AdapterErrorKind::NotFound
            | AdapterErrorKind::Cancellation
            | AdapterErrorKind::Protocol
            | AdapterErrorKind::Unknown => StorageFailureKind::Unknown,
        },
        dactyl_db::DactylError::Config(_) | dactyl_db::DactylError::UnsupportedOperation(_) => {
            StorageFailureKind::Capability
        }
        dactyl_db::DactylError::ColumnNotFound(_) | dactyl_db::DactylError::Conversion(_) => {
            StorageFailureKind::Value
        }
    }
}

fn classify_storage_error(err: &crate::core::db::Error) -> StorageFailureKind {
    match err {
        crate::core::db::Error::Dactyl(error) => classify_dactyl_error(error),
        crate::core::db::Error::Io(_) => StorageFailureKind::Io,
        crate::core::db::Error::StorageOwner(_) => StorageFailureKind::Unknown,
        crate::core::db::Error::QueryReturnedNoRows => StorageFailureKind::Query,
        crate::core::db::Error::FromSqlConversionFailure(_, _, _)
        | crate::core::db::Error::ToSqlConversionFailure(_)
        | crate::core::db::Error::InvalidColumnType(_, _, _) => StorageFailureKind::Value,
        crate::core::db::Error::InvalidParameterName(_) | crate::core::db::Error::InvalidQuery => {
            StorageFailureKind::Query
        }
    }
}

fn classify_storage_message(message: &str) -> StorageFailureKind {
    let lower = message.to_ascii_lowercase();
    if lower.contains("storage_lock_timeout")
        || lower.contains("storage lock timeout")
        || lower.contains("storage_pool_lock_timeout")
        || lower.contains("storage pool lock timeout")
        || lower.contains("database is locked")
        || lower.contains("databasebusy")
        || lower.contains("storage contention")
        || lower.contains("extended_code: 522")
    {
        StorageFailureKind::Contention
    } else if lower.contains("disk i/o error") {
        StorageFailureKind::Io
    } else if lower.contains("constraint failed")
        || lower.contains("unique constraint")
        || lower.contains("foreign key constraint")
    {
        StorageFailureKind::Constraint
    } else {
        StorageFailureKind::Unknown
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/core/error_tests.rs"]
mod tests;
