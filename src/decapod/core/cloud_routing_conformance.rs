//! Source-bound Cloud routing 1:1 operation parity matrix and Supabase Postgres conformance verifier (#1369).
//!
//! Encodes the `#1369` acceptance contract:
//! - `repo.backend = local|cloud` remains the sole user-facing selector; Cloud uses Dactyl's
//!   managed Supabase connector with authenticated Propodus authority and Supabase PostgreSQL.
//! - Every supported logical operation in the canonical local datastore is enumerated in a
//!   source-bound parity matrix alongside explicit typed refusals for unsupported operations.
//! - Cloud authentication failure, revoked grants, unreachable service, mismatch, or uncertain
//!   write is always a typed non-success—never automatic local SQLite fallback.
//! - `IsolatedLocalFixture`, `RealLocalPostgres`, and `ActualHostedSupabase` evidence remain
//!   strictly separated so local fixture results never claim hosted Postgres proof.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Schema version for `#1369` Cloud routing conformance reports.
pub const CLOUD_ROUTING_CONFORMANCE_SCHEMA_VERSION: &str = "decapod.cloud-routing-conformance.v1";

/// Logical datastore operations governed by the 1:1 Local/Cloud parity matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogicalDatastoreOperation {
    TodoCreate,
    TodoClaimFenced,
    TodoRenewLease,
    TodoComplete,
    TodoListRead,
    EventAppend,
    CommitProofAttest,
    CommitProofQuery,
    WorkspaceCustodyBind,
    DirectSqliteFileAccess,
}

/// Advertised parity status for a logical operation on `backend = "cloud"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudOperationParityStatus {
    /// 1:1 semantic parity supported over authenticated Cloud transport.
    SupportedParity,
    /// Explicitly unsupported on Cloud; must return a typed refusal and never fall back to SQLite.
    ExplicitlyUnsupported,
}

/// Source-bound matrix entry pairing a logical operation with its Local/Cloud contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationParityEntry {
    pub operation: LogicalDatastoreOperation,
    pub local_supported: bool,
    pub cloud_status: CloudOperationParityStatus,
    pub cloud_unsupported_code: Option<&'static str>,
    pub requires_fencing_or_cas: bool,
    pub permits_local_sqlite_fallback: bool,
}

/// Return the canonical source-bound Local/Cloud 1:1 logical operation parity matrix.
pub fn canonical_cloud_operation_parity_matrix() -> Vec<OperationParityEntry> {
    vec![
        OperationParityEntry {
            operation: LogicalDatastoreOperation::TodoCreate,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: false,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::TodoClaimFenced,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: true,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::TodoRenewLease,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: true,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::TodoComplete,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: true,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::TodoListRead,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: false,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::EventAppend,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: false,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::CommitProofAttest,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: true,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::CommitProofQuery,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: false,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::WorkspaceCustodyBind,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::SupportedParity,
            cloud_unsupported_code: None,
            requires_fencing_or_cas: true,
            permits_local_sqlite_fallback: false,
        },
        OperationParityEntry {
            operation: LogicalDatastoreOperation::DirectSqliteFileAccess,
            local_supported: true,
            cloud_status: CloudOperationParityStatus::ExplicitlyUnsupported,
            cloud_unsupported_code: Some("CLOUD_DIRECT_SQLITE_FORBIDDEN"),
            requires_fencing_or_cas: false,
            permits_local_sqlite_fallback: false,
        },
    ]
}

/// Distinct execution environments that must never be conflated in `#1369` proof reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionEnvironmentClass {
    IsolatedLocalFixture,
    RealLocalPostgres,
    ActualHostedSupabase,
}

/// Twelve required proof-matrix scenarios from `#1369`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudRoutingScenarioKind {
    CloudInitAndPaidSession,
    TwoCloneOneWinnerClaimFencing,
    SharedEntitledRepoAccess,
    DeniedUnrelatedUser,
    DeniedUnpaidRepo,
    StableRepoIdentityThroughRename,
    StaleLeaseAndCasRejection,
    LostAckUncertainWriteIdempotentRetry,
    RevokedDeviceOrInvalidToken,
    CommitBoundProofDiscoveryAndStaleness,
    BoundedQuotaAndResourcePressure,
    OpaqueIdentityAndSecretHygiene,
}

/// Ordered list of all 12 required `#1369` scenarios.
pub fn required_cloud_routing_scenarios() -> &'static [CloudRoutingScenarioKind] {
    &[
        CloudRoutingScenarioKind::CloudInitAndPaidSession,
        CloudRoutingScenarioKind::TwoCloneOneWinnerClaimFencing,
        CloudRoutingScenarioKind::SharedEntitledRepoAccess,
        CloudRoutingScenarioKind::DeniedUnrelatedUser,
        CloudRoutingScenarioKind::DeniedUnpaidRepo,
        CloudRoutingScenarioKind::StableRepoIdentityThroughRename,
        CloudRoutingScenarioKind::StaleLeaseAndCasRejection,
        CloudRoutingScenarioKind::LostAckUncertainWriteIdempotentRetry,
        CloudRoutingScenarioKind::RevokedDeviceOrInvalidToken,
        CloudRoutingScenarioKind::CommitBoundProofDiscoveryAndStaleness,
        CloudRoutingScenarioKind::BoundedQuotaAndResourcePressure,
        CloudRoutingScenarioKind::OpaqueIdentityAndSecretHygiene,
    ]
}

/// Observed result of a single `#1369` conformance scenario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudRoutingScenarioObservation {
    pub scenario: CloudRoutingScenarioKind,
    pub environment: ExecutionEnvironmentClass,
    pub passed: bool,
    /// True when the scenario independently verified persisted remote state (not just client return).
    pub independent_state_readback: bool,
    /// True if any local shadow `.decapod/data/*.db` SQLite file was created or mutated.
    pub local_sqlite_touched: bool,
    /// True if any secret, service-role key, bearer token, or private commercial identifier leaked.
    pub secret_or_credential_leaked: bool,
    /// For commit-bound proof scenarios, confirms prior proof became stale after commit/policy drift
    /// while remaining queryable as historical evidence.
    pub historical_proof_retained_and_drift_invalidated: Option<bool>,
    pub detail: String,
}

/// Verdict for a `#1369` Cloud routing conformance evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudRoutingConformanceVerdict {
    PassedAllEnvironments,
    PassedScopedEnvironmentOnly,
    FailedInvariant,
}

/// Machine-readable report produced by `evaluate_cloud_routing_conformance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudRoutingConformanceReport {
    pub schema_version: String,
    pub verdict: CloudRoutingConformanceVerdict,
    pub parity_matrix_count: usize,
    pub observed_scenario_count: usize,
    pub missing_scenarios: Vec<CloudRoutingScenarioKind>,
    pub isolated_fixture_passed: bool,
    pub real_local_postgres_passed: bool,
    pub actual_hosted_supabase_passed: bool,
    pub zero_local_sqlite_fallback_verified: bool,
    pub blockers: Vec<String>,
}

/// Evaluate `#1369` Cloud routing conformance observations across environments without
/// conflating local fixtures with hosted Supabase Postgres proof.
pub fn evaluate_cloud_routing_conformance(
    observations: &[CloudRoutingScenarioObservation],
) -> CloudRoutingConformanceReport {
    let matrix = canonical_cloud_operation_parity_matrix();
    let mut blockers = Vec::new();
    let mut zero_sqlite = true;

    let mut seen_scenarios = BTreeSet::new();
    let mut env_counts: [usize; 3] = [0, 0, 0];
    let mut env_failed: [bool; 3] = [false, false, false];

    for obs in observations {
        seen_scenarios.insert(obs.scenario);
        let env_idx = match obs.environment {
            ExecutionEnvironmentClass::IsolatedLocalFixture => 0,
            ExecutionEnvironmentClass::RealLocalPostgres => 1,
            ExecutionEnvironmentClass::ActualHostedSupabase => 2,
        };
        env_counts[env_idx] += 1;

        if obs.local_sqlite_touched {
            zero_sqlite = false;
            env_failed[env_idx] = true;
            blockers.push(format!(
                "CLOUD_SHADOW_LOCAL_SQLITE_TOUCHED:{:?}",
                obs.scenario
            ));
        }
        if obs.secret_or_credential_leaked {
            env_failed[env_idx] = true;
            blockers.push(format!(
                "CLOUD_CREDENTIAL_OR_SECRET_LEAKED:{:?}",
                obs.scenario
            ));
        }
        if !obs.independent_state_readback {
            env_failed[env_idx] = true;
            blockers.push(format!(
                "CLOUD_INDEPENDENT_READBACK_MISSING:{:?}",
                obs.scenario
            ));
        }
        if obs.scenario == CloudRoutingScenarioKind::CommitBoundProofDiscoveryAndStaleness
            && obs.historical_proof_retained_and_drift_invalidated != Some(true)
        {
            env_failed[env_idx] = true;
            blockers.push("CLOUD_COMMIT_PROOF_DRIFT_INVALIDATION_UNPROVEN".to_string());
        }
        if !obs.passed {
            env_failed[env_idx] = true;
            blockers.push(format!("CLOUD_ROUTING_SCENARIO_FAILED:{:?}", obs.scenario));
        }
    }

    let missing_scenarios: Vec<CloudRoutingScenarioKind> = required_cloud_routing_scenarios()
        .iter()
        .copied()
        .filter(|s| !seen_scenarios.contains(s))
        .collect();
    if !missing_scenarios.is_empty() {
        blockers.push(format!(
            "CLOUD_ROUTING_MATRIX_INCOMPLETE:missing={}",
            missing_scenarios.len()
        ));
    }

    let required_count = required_cloud_routing_scenarios().len();
    let isolated_fixture_passed = env_counts[0] >= required_count && !env_failed[0];
    let real_local_postgres_passed = env_counts[1] >= required_count && !env_failed[1];
    let actual_hosted_supabase_passed = env_counts[2] >= required_count && !env_failed[2];

    let verdict = if !blockers.is_empty() {
        CloudRoutingConformanceVerdict::FailedInvariant
    } else if isolated_fixture_passed && real_local_postgres_passed && actual_hosted_supabase_passed
    {
        CloudRoutingConformanceVerdict::PassedAllEnvironments
    } else {
        CloudRoutingConformanceVerdict::PassedScopedEnvironmentOnly
    };

    CloudRoutingConformanceReport {
        schema_version: CLOUD_ROUTING_CONFORMANCE_SCHEMA_VERSION.to_string(),
        verdict,
        parity_matrix_count: matrix.len(),
        observed_scenario_count: observations.len(),
        missing_scenarios,
        isolated_fixture_passed,
        real_local_postgres_passed,
        actual_hosted_supabase_passed,
        zero_local_sqlite_fallback_verified: zero_sqlite,
        blockers,
    }
}
