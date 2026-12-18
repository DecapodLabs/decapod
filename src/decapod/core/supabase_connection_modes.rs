//! Protected hosted Supabase service and connection-mode contract verifier (#1378).
//!
//! Aligns with `docs/book/src/reference/supabase-validation.md`:
//! - Declares exact support and prepared-statement / transaction behavior for all three
//!   service-side Supabase PostgreSQL connection modes (`Direct`, `SessionPooler`,
//!   `TransactionPooler`), explicitly marking unsupported protocol features rather than
//!   assuming uniform driver behavior.
//! - Enforces the protected fixture contract (`DECAPOD_SUPABASE_HOSTED_PROOF=1`, HTTPS
//!   endpoint, disposable/namespaced data, outside Git, restrictive permissions, all 7
//!   documented denial cases, receipt version `5`, and exact 5-event ledger sequence
//!   `task.add -> task.claim -> task.release -> task.claim -> task.done`).
//! - Verifies deterministic cleanup after BOTH success and failure while keeping secrets
//!   strictly excluded from Git, logs, and artifacts.
//! - Preserves `Unavailable`, `Failed`, and `Passed` as strictly distinct outcomes.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Schema version for `#1378` protected hosted Supabase connection-mode proof reports.
pub const SUPABASE_CONNECTION_MODES_SCHEMA_VERSION: &str =
    "decapod.supabase-hosted-connection-modes.v1";

/// Expected receipt version documented in `docs/book/src/reference/supabase-validation.md`.
pub const EXPECTED_SUPABASE_RECEIPT_VERSION: u32 = 5;

/// Exact five-event sequence required in the client receipt and service-side ledger.
pub const EXPECTED_SUPABASE_LIFECYCLE_EVENTS: &[&str] = &[
    "task.add",
    "task.claim",
    "task.release",
    "task.claim",
    "task.done",
];

/// Seven required authorization denial cases documented in `supabase-validation.md`.
pub const REQUIRED_SUPABASE_DENIAL_CASES: &[&str] = &[
    "cross_org",
    "wrong_group",
    "wrong_team",
    "unauthorized_user",
    "insufficient_access",
    "revoked_access",
    "expired_session",
];

/// Service-side Supabase PostgreSQL connection modes evaluated by `#1378`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupabaseConnectionMode {
    Direct,
    SessionPooler,
    TransactionPooler,
}

/// Support classification for a service-side Supabase connection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionModeSupport {
    Supported,
    SupportedWithConstraints,
    Unsupported,
}

/// Source-bound capability declaration for a Supabase connection mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionModeContract {
    pub mode: SupabaseConnectionMode,
    pub support: ConnectionModeSupport,
    pub named_prepared_statements_supported: bool,
    pub transaction_scoped_atomicity_supported: bool,
    pub session_level_locks_supported: bool,
    pub constraint_note: &'static str,
}

/// Return the canonical service-side Supabase connection-mode matrix.
pub fn canonical_supabase_connection_mode_matrix() -> Vec<ConnectionModeContract> {
    vec![
        ConnectionModeContract {
            mode: SupabaseConnectionMode::Direct,
            support: ConnectionModeSupport::Supported,
            named_prepared_statements_supported: true,
            transaction_scoped_atomicity_supported: true,
            session_level_locks_supported: true,
            constraint_note: "Direct PostgreSQL connection supports named prepared statements, full multi-statement transactions, and session locks.",
        },
        ConnectionModeContract {
            mode: SupabaseConnectionMode::SessionPooler,
            support: ConnectionModeSupport::Supported,
            named_prepared_statements_supported: true,
            transaction_scoped_atomicity_supported: true,
            session_level_locks_supported: true,
            constraint_note: "Supavisor session pooler preserves backend session state for prepared statements and transaction rollbacks.",
        },
        ConnectionModeContract {
            mode: SupabaseConnectionMode::TransactionPooler,
            support: ConnectionModeSupport::SupportedWithConstraints,
            named_prepared_statements_supported: false,
            transaction_scoped_atomicity_supported: true,
            session_level_locks_supported: false,
            constraint_note: "Supavisor transaction pooler requires unnamed/disabled prepared statements and forbids session-scoped advisory locks while preserving single-transaction batch atomicity.",
        },
    ]
}

/// Protected hosted fixture metadata (non-secret; raw credentials never appear here).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedHostedFixtureSpec {
    pub hosted_proof_opt_in: bool,
    pub endpoint_url: String,
    pub disposable_namespace: bool,
    pub outside_git_tree: bool,
    pub restrictive_file_mode_0600: bool,
    pub distinct_allowed_principals: u32,
    pub denial_cases_present: Vec<String>,
}

/// Observed service-side and client-side proof evidence for one connection mode run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedConnectionModeObservation {
    pub mode: SupabaseConnectionMode,
    pub receipt_version: u32,
    pub observed_events: Vec<String>,
    pub single_winner_claim_verified: bool,
    pub atomic_task_event_rollback_verified: bool,
    pub type_and_count_handling_verified: bool,
    pub prepared_statement_behavior_verified: bool,
    pub denials_verified: Vec<String>,
    pub cleanup_verified_on_success: bool,
    pub cleanup_verified_on_failure: bool,
    pub secret_material_detected: bool,
}

/// Strictly distinct hosted proof outcomes required by `#1378`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostedProofOutcome {
    Passed,
    Failed,
    Unavailable,
}

/// Machine-readable report emitted by `evaluate_hosted_supabase_connection_proof`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostedSupabaseProofReport {
    pub schema_version: String,
    pub outcome: HostedProofOutcome,
    pub verified_modes: Vec<SupabaseConnectionMode>,
    pub missing_denial_cases: Vec<String>,
    pub deterministic_cleanup_verified: bool,
    pub blockers: Vec<String>,
    pub unavailable_reason: Option<String>,
}

/// Evaluate a protected hosted Supabase proof run while strictly distinguishing
/// `Unavailable`, `Failed`, and `Passed`.
pub fn evaluate_hosted_supabase_connection_proof(
    fixture: &ProtectedHostedFixtureSpec,
    observations: &[HostedConnectionModeObservation],
) -> HostedSupabaseProofReport {
    if !fixture.hosted_proof_opt_in {
        return HostedSupabaseProofReport {
            schema_version: SUPABASE_CONNECTION_MODES_SCHEMA_VERSION.to_string(),
            outcome: HostedProofOutcome::Unavailable,
            verified_modes: Vec::new(),
            missing_denial_cases: Vec::new(),
            deterministic_cleanup_verified: false,
            blockers: Vec::new(),
            unavailable_reason: Some(
                "DECAPOD_SUPABASE_HOSTED_PROOF=1 not set; hosted proof not executed".to_string(),
            ),
        };
    }

    let mut blockers = Vec::new();
    let endpoint_lower = fixture.endpoint_url.to_ascii_lowercase();
    if !endpoint_lower.starts_with("https://") {
        blockers.push("HOSTED_ENDPOINT_HTTPS_REQUIRED".to_string());
    }
    if !fixture.disposable_namespace {
        blockers.push("HOSTED_FIXTURE_MUST_BE_DISPOSABLE".to_string());
    }
    if !fixture.outside_git_tree {
        blockers.push("HOSTED_FIXTURE_MUST_BE_OUTSIDE_GIT".to_string());
    }
    if !fixture.restrictive_file_mode_0600 {
        blockers.push("HOSTED_FIXTURE_REQUIRES_0600_PERMISSIONS".to_string());
    }
    if fixture.distinct_allowed_principals < 2 {
        blockers.push("HOSTED_FIXTURE_REQUIRES_TWO_DISTINCT_PRINCIPALS".to_string());
    }

    let fixture_denials: BTreeSet<&str> = fixture
        .denial_cases_present
        .iter()
        .map(String::as_str)
        .collect();
    let mut missing_denials = Vec::new();
    for &req in REQUIRED_SUPABASE_DENIAL_CASES {
        if !fixture_denials.contains(req) {
            missing_denials.push(req.to_string());
        }
    }
    if !missing_denials.is_empty() {
        blockers.push(format!(
            "HOSTED_FIXTURE_MISSING_DENIAL_CASES:{}",
            missing_denials.join(",")
        ));
    }

    if observations.is_empty() {
        return HostedSupabaseProofReport {
            schema_version: SUPABASE_CONNECTION_MODES_SCHEMA_VERSION.to_string(),
            outcome: HostedProofOutcome::Unavailable,
            verified_modes: Vec::new(),
            missing_denial_cases: missing_denials,
            deterministic_cleanup_verified: false,
            blockers,
            unavailable_reason: Some(
                "No hosted Supabase connection-mode observations captured".to_string(),
            ),
        };
    }

    let expected_events: Vec<&str> = EXPECTED_SUPABASE_LIFECYCLE_EVENTS.to_vec();
    let mut verified_modes = Vec::new();
    let mut all_cleanup_ok = true;

    for obs in observations {
        let mut mode_ok = true;
        if obs.secret_material_detected {
            mode_ok = false;
            blockers.push(format!("HOSTED_SECRET_LEAK_DETECTED:{:?}", obs.mode));
        }
        if obs.receipt_version != EXPECTED_SUPABASE_RECEIPT_VERSION {
            mode_ok = false;
            blockers.push(format!("HOSTED_RECEIPT_VERSION_MISMATCH:{:?}", obs.mode));
        }
        let observed_refs: Vec<&str> = obs.observed_events.iter().map(String::as_str).collect();
        if observed_refs != expected_events {
            mode_ok = false;
            blockers.push(format!("HOSTED_EVENT_SEQUENCE_MISMATCH:{:?}", obs.mode));
        }
        if !obs.single_winner_claim_verified {
            mode_ok = false;
            blockers.push(format!("HOSTED_SINGLE_WINNER_CLAIM_FAILED:{:?}", obs.mode));
        }
        if !obs.atomic_task_event_rollback_verified {
            mode_ok = false;
            blockers.push(format!("HOSTED_ATOMIC_ROLLBACK_FAILED:{:?}", obs.mode));
        }
        if !obs.type_and_count_handling_verified {
            mode_ok = false;
            blockers.push(format!("HOSTED_TYPE_COUNT_CHECK_FAILED:{:?}", obs.mode));
        }
        if !obs.prepared_statement_behavior_verified {
            mode_ok = false;
            blockers.push(format!(
                "HOSTED_PREPARED_STATEMENT_MODE_FAILED:{:?}",
                obs.mode
            ));
        }
        let obs_denials: BTreeSet<&str> = obs.denials_verified.iter().map(String::as_str).collect();
        for &req in REQUIRED_SUPABASE_DENIAL_CASES {
            if !obs_denials.contains(req) {
                mode_ok = false;
                blockers.push(format!("HOSTED_DENIAL_NOT_VERIFIED:{:?}:{req}", obs.mode));
            }
        }
        if !obs.cleanup_verified_on_success || !obs.cleanup_verified_on_failure {
            mode_ok = false;
            all_cleanup_ok = false;
            blockers.push(format!(
                "HOSTED_DETERMINISTIC_CLEANUP_INCOMPLETE:{:?}",
                obs.mode
            ));
        }

        if mode_ok {
            verified_modes.push(obs.mode);
        }
    }

    let outcome = if blockers.is_empty() {
        HostedProofOutcome::Passed
    } else {
        HostedProofOutcome::Failed
    };

    HostedSupabaseProofReport {
        schema_version: SUPABASE_CONNECTION_MODES_SCHEMA_VERSION.to_string(),
        outcome,
        verified_modes,
        missing_denial_cases: missing_denials,
        deterministic_cleanup_verified: all_cleanup_ok && blockers.is_empty(),
        blockers,
        unavailable_reason: None,
    }
}
