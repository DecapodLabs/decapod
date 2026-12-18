//! Multi-organization Cloud tenancy isolation, two-client bounded paginated
//! readback convergence, and service-transition continuity parity evaluator (#1895).
//!
//! Verifies:
//! - Strict tenant isolation across organization-scoped hosted databases with
//!   zero cross-org entity/event leakage and zero silent Local SQLite fallback.
//! - Independent readback convergence across two distinct clients/workspaces
//!   spanning more than one page (`pages_fetched >= 2`), matching exact entity
//!   revisions, event sequences, supported relationships, and acknowledged
//!   operations without lost or duplicate effects.
//! - Service unavailability and recovery continuity preserving repository
//!   identity, persisted claims/proofs, resource accounting, and reconciled
//!   unknown outcomes without creating local SQLite during outage.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const CLOUD_TENANCY_PARITY_SCHEMA_VERSION: &str = "decapod.cloud-tenancy-parity.v1";

/// Tenant database binding separating configured vs effective backend and
/// explicit local historical artifacts from authorized hosted state (#1895).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TenantDatabaseBinding {
    pub org_id: String,
    pub project_id: String,
    pub repo_slug: String,
    pub database_namespace: String,
    pub configured_backend: String,
    pub effective_backend: String,
    pub explicit_local_history_present: bool,
    pub local_sqlite_fallback_detected: bool,
}

/// Independent bounded readback captured by one client/workspace beyond one page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaginatedClientReadback {
    pub client_id: String,
    pub workspace_id: String,
    pub org_id: String,
    pub project_id: String,
    pub pages_fetched: u32,
    pub page_size: u32,
    pub truncated_or_partial_history: bool,
    /// Exact `entity_id -> revision` observed via independent readback.
    pub entity_revisions: BTreeMap<String, u64>,
    /// Ordered `(stream, seq)` event cursor trace observed via independent readback.
    pub event_sequences: Vec<(String, u64)>,
    /// Supported relationship tuples `(src_id, rel_kind, dst_id)`.
    pub relationships: BTreeSet<(String, String, String)>,
    /// Operation IDs acknowledged to callers and verified present on readback.
    pub acknowledged_operation_ids: BTreeSet<String>,
    /// Any duplicate effect IDs observed for the same operation ID.
    pub duplicate_operation_ids: BTreeSet<String>,
}

/// Service outage & recovery observation under disposable failure fixtures (#1895).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceTransitionObservation {
    pub outage_injected: bool,
    pub unknown_outcome_operation_ids: BTreeSet<String>,
    pub reconciled_operation_ids: BTreeSet<String>,
    pub pre_outage_repo_id: String,
    pub post_recovery_repo_id: String,
    pub pre_outage_claim_ids: BTreeSet<String>,
    pub post_recovery_claim_ids: BTreeSet<String>,
    pub resource_accounting_consistent: bool,
    pub local_sqlite_created_during_outage: bool,
}

/// Typed fail-closed blocker codes for Cloud tenancy & convergence parity (#1895).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum TenancyParityBlockerCode {
    DistinctOrganizationsRequired,
    SharedDatabaseNamespaceAcrossOrgs,
    EffectiveBackendNotCloud,
    SilentLocalSqliteFallbackDetected,
    CrossOrganizationLeakDetected,
    DistinctClientsAndWorkspacesRequired,
    MultiPageReadbackNotExercised,
    ClientReadbackRevisionDivergence,
    ClientReadbackEventSequenceDivergence,
    ClientReadbackRelationshipDivergence,
    LostAcknowledgedEffect,
    DuplicateAcknowledgedEffect,
    PartialOrUnsupportedHistoryIncomplete,
    UnreconciledUnknownOutcome,
    RepositoryIdentityDrifted,
    ServiceTransitionClaimLoss,
    ResourceAccountingInconsistent,
}

/// Complete qualification input across two organizations, two independent clients
/// in the primary organization, and a service-transition outage/recovery cycle.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudTenancyParityRequest {
    pub primary_tenant: TenantDatabaseBinding,
    pub secondary_tenant: TenantDatabaseBinding,
    pub primary_client_a: PaginatedClientReadback,
    pub primary_client_b: PaginatedClientReadback,
    pub secondary_client: PaginatedClientReadback,
    pub expected_acknowledged_operations: BTreeSet<String>,
    pub service_transition: ServiceTransitionObservation,
    pub live_hosted_execution_verified: bool,
}

/// Deterministic qualification verdict for Cloud tenancy isolation, two-client
/// paginated readback convergence, and service-transition continuity (#1895).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CloudTenancyParityVerdict {
    pub schema_version: String,
    pub binary_version: String,
    pub parity_verified: bool,
    pub tenant_isolation_verified: bool,
    pub two_client_readback_converged: bool,
    pub multi_page_readback_verified: bool,
    pub service_transition_verified: bool,
    pub zero_local_sqlite_fallback: bool,
    pub hosted_execution_scope: String,
    pub cross_org_leaked_entity_ids: Vec<String>,
    pub blockers: Vec<TenancyParityBlockerCode>,
    pub verdict_digest: String,
}

/// Evaluate organization-isolated Cloud parity, two-client paginated readback,
/// and service-transition recovery without local SQLite fallback (#1895).
#[must_use]
pub fn evaluate_cloud_tenancy_parity(
    request: &CloudTenancyParityRequest,
) -> CloudTenancyParityVerdict {
    let mut blockers = BTreeSet::new();

    // 1. Organization isolation & backend invariants.
    if request.primary_tenant.org_id == request.secondary_tenant.org_id {
        blockers.insert(TenancyParityBlockerCode::DistinctOrganizationsRequired);
    }
    if request.primary_tenant.database_namespace == request.secondary_tenant.database_namespace {
        blockers.insert(TenancyParityBlockerCode::SharedDatabaseNamespaceAcrossOrgs);
    }
    for tenant in [&request.primary_tenant, &request.secondary_tenant] {
        if !tenant.configured_backend.eq_ignore_ascii_case("cloud")
            || !tenant.effective_backend.eq_ignore_ascii_case("cloud")
        {
            blockers.insert(TenancyParityBlockerCode::EffectiveBackendNotCloud);
        }
        if tenant.local_sqlite_fallback_detected {
            blockers.insert(TenancyParityBlockerCode::SilentLocalSqliteFallbackDetected);
        }
    }

    // Cross-organization entity ID leak detection across primary vs secondary tenant readbacks.
    let primary_ids: BTreeSet<&String> = request.primary_client_a.entity_revisions.keys().collect();
    let secondary_ids: BTreeSet<&String> =
        request.secondary_client.entity_revisions.keys().collect();
    let cross_org_leaked_entity_ids: Vec<String> = primary_ids
        .intersection(&secondary_ids)
        .map(|s| (*s).clone())
        .collect();
    if !cross_org_leaked_entity_ids.is_empty() {
        blockers.insert(TenancyParityBlockerCode::CrossOrganizationLeakDetected);
    }

    // 2. Two independent clients/workspaces & multi-page bounded readback convergence.
    let a = &request.primary_client_a;
    let b = &request.primary_client_b;
    if a.client_id == b.client_id || a.workspace_id == b.workspace_id {
        blockers.insert(TenancyParityBlockerCode::DistinctClientsAndWorkspacesRequired);
    }
    if a.pages_fetched < 2 || b.pages_fetched < 2 {
        blockers.insert(TenancyParityBlockerCode::MultiPageReadbackNotExercised);
    }
    if a.truncated_or_partial_history || b.truncated_or_partial_history {
        blockers.insert(TenancyParityBlockerCode::PartialOrUnsupportedHistoryIncomplete);
    }
    if a.entity_revisions != b.entity_revisions {
        blockers.insert(TenancyParityBlockerCode::ClientReadbackRevisionDivergence);
    }
    if a.event_sequences != b.event_sequences {
        blockers.insert(TenancyParityBlockerCode::ClientReadbackEventSequenceDivergence);
    }
    if a.relationships != b.relationships {
        blockers.insert(TenancyParityBlockerCode::ClientReadbackRelationshipDivergence);
    }
    if !request
        .expected_acknowledged_operations
        .is_subset(&a.acknowledged_operation_ids)
        || !request
            .expected_acknowledged_operations
            .is_subset(&b.acknowledged_operation_ids)
    {
        blockers.insert(TenancyParityBlockerCode::LostAcknowledgedEffect);
    }
    if !a.duplicate_operation_ids.is_empty() || !b.duplicate_operation_ids.is_empty() {
        blockers.insert(TenancyParityBlockerCode::DuplicateAcknowledgedEffect);
    }

    // 3. Service-transition outage & recovery continuity (#1895 / #2163).
    let st = &request.service_transition;
    if st.local_sqlite_created_during_outage {
        blockers.insert(TenancyParityBlockerCode::SilentLocalSqliteFallbackDetected);
    }
    if st.pre_outage_repo_id != st.post_recovery_repo_id {
        blockers.insert(TenancyParityBlockerCode::RepositoryIdentityDrifted);
    }
    if !st
        .pre_outage_claim_ids
        .is_subset(&st.post_recovery_claim_ids)
    {
        blockers.insert(TenancyParityBlockerCode::ServiceTransitionClaimLoss);
    }
    if !st
        .unknown_outcome_operation_ids
        .is_subset(&st.reconciled_operation_ids)
    {
        blockers.insert(TenancyParityBlockerCode::UnreconciledUnknownOutcome);
    }
    if !st.resource_accounting_consistent {
        blockers.insert(TenancyParityBlockerCode::ResourceAccountingInconsistent);
    }

    let tenant_isolation_verified = !blockers
        .contains(&TenancyParityBlockerCode::DistinctOrganizationsRequired)
        && !blockers.contains(&TenancyParityBlockerCode::SharedDatabaseNamespaceAcrossOrgs)
        && !blockers.contains(&TenancyParityBlockerCode::CrossOrganizationLeakDetected);
    let multi_page_readback_verified =
        !blockers.contains(&TenancyParityBlockerCode::MultiPageReadbackNotExercised);
    let two_client_readback_converged = !blockers
        .contains(&TenancyParityBlockerCode::DistinctClientsAndWorkspacesRequired)
        && multi_page_readback_verified
        && !blockers.contains(&TenancyParityBlockerCode::ClientReadbackRevisionDivergence)
        && !blockers.contains(&TenancyParityBlockerCode::ClientReadbackEventSequenceDivergence)
        && !blockers.contains(&TenancyParityBlockerCode::ClientReadbackRelationshipDivergence)
        && !blockers.contains(&TenancyParityBlockerCode::LostAcknowledgedEffect)
        && !blockers.contains(&TenancyParityBlockerCode::DuplicateAcknowledgedEffect)
        && !blockers.contains(&TenancyParityBlockerCode::PartialOrUnsupportedHistoryIncomplete);
    let service_transition_verified = !blockers
        .contains(&TenancyParityBlockerCode::RepositoryIdentityDrifted)
        && !blockers.contains(&TenancyParityBlockerCode::ServiceTransitionClaimLoss)
        && !blockers.contains(&TenancyParityBlockerCode::UnreconciledUnknownOutcome)
        && !blockers.contains(&TenancyParityBlockerCode::ResourceAccountingInconsistent)
        && !st.local_sqlite_created_during_outage;
    let zero_local_sqlite_fallback =
        !blockers.contains(&TenancyParityBlockerCode::SilentLocalSqliteFallbackDetected);

    let blockers_vec: Vec<TenancyParityBlockerCode> = blockers.into_iter().collect();
    let parity_verified = blockers_vec.is_empty();
    let hosted_execution_scope = if request.live_hosted_execution_verified {
        "authorized_hosted_execution".to_owned()
    } else {
        "disposable_offline_parity_fixture".to_owned()
    };

    let digest_payload = serde_json::json!({
        "schema_version": CLOUD_TENANCY_PARITY_SCHEMA_VERSION,
        "primary_org": request.primary_tenant.org_id,
        "secondary_org": request.secondary_tenant.org_id,
        "parity_verified": parity_verified,
        "hosted_execution_scope": hosted_execution_scope,
        "cross_org_leaked_entity_ids": cross_org_leaked_entity_ids,
        "blockers": blockers_vec,
    });
    let verdict_digest = format!(
        "{:x}",
        Sha256::digest(digest_payload.to_string().as_bytes())
    );

    CloudTenancyParityVerdict {
        schema_version: CLOUD_TENANCY_PARITY_SCHEMA_VERSION.to_owned(),
        binary_version: env!("CARGO_PKG_VERSION").to_owned(),
        parity_verified,
        tenant_isolation_verified,
        two_client_readback_converged,
        multi_page_readback_verified,
        service_transition_verified,
        zero_local_sqlite_fallback,
        hosted_execution_scope,
        cross_org_leaked_entity_ids,
        blockers: blockers_vec,
        verdict_digest,
    }
}
