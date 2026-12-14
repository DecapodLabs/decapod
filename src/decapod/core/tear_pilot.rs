//! Anomaly Tear bounded deterministic model exploration and exact counterexample
//! replay pilot (`#2382`, companion pilot #2 under `#2380`).
//!
//! Design invariants:
//! - Separate verification lane only: zero changes to `decapod validate`, CI gates,
//!   or default `init`; bounded exploration NEVER grants validation/publication
//!   readiness (`grants_validation_readiness = false`, `is_exhaustive_proof = false`).
//! - Pinned upstream contract grounded in `anomalyco/tear` commit
//!   `0ec1fd441f5b0ab795ccaf195c20804da3d31a1a` (MIT license, `tear-cli 0.3.1`,
//!   `DETERMINISM.md` Rings 0–3, exit codes `0=pass`, `1=fail`, `2=unknown/bounded`,
//!   `3=error`, and `tpbt1_` replay tokens).
//! - Exercises Decapod's ACTUAL Rust repository-scoped custody state machine
//!   (`claim_task_with_lease`, `renew_claim_lease`, `yield_claim_lease`,
//!   `update_status`, `get_task`, and SQLite `request_dedupe` receipt reconciliation)
//!   against real disposable Local SQLite stores. No shadow governance engine and no
//!   production clock/scheduler modifications.
//! - Explicitly separates real exercised SQLite operations from controlled stand-ins
//!   and reference-model expectations, and fails closed on exact-replay claims
//!   whenever `uncontrolled_external_effects` is non-empty.
//! - Fails closed on missing/unpinned external `tear` CLI binary, empty output,
//!   timed-out exploration, unverified/zero-trial results, and stale/mismatched
//!   candidate, model, seed, or scheduler bindings.

use crate::core::db::{self, Connection, OptionalExtension};
use crate::core::store::{Store, StoreKind};
use crate::core::todo::{
    ClaimMode, claim_task_with_lease, get_task, initialize_todo_db, renew_claim_lease,
    todo_db_path, update_status, yield_claim_lease,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

pub const TEAR_PILOT_SCHEMA: &str = "decapod.tear-pilot.v1";
pub const TEAR_UPSTREAM_REPO: &str = "https://github.com/anomalyco/tear";
pub const TEAR_PINNED_COMMIT: &str = "0ec1fd441f5b0ab795ccaf195c20804da3d31a1a";
pub const TEAR_PINNED_CLI_VERSION: &str = "0.3.1";
pub const TEAR_LICENSE: &str = "MIT";
pub const TEAR_REPLAY_TOKEN_PREFIX: &str = "tpbt1_";
pub const TEAR_PILOT_TOKEN_PREFIX: &str = "tpbt1_decapod_";

pub const INV_SINGLE_CUSTODY_OWNER: &str = "INV-SINGLE-CUSTODY-OWNER";
pub const INV_NO_ACK_LOSS_OR_DUPLICATE: &str = "INV-NO-ACK-LOSS-OR-DUPLICATE";
pub const INV_NO_STALE_GEN_MUTATION: &str = "INV-NO-STALE-GEN-MUTATION";
pub const INV_TRUTHFUL_UNKNOWN_OUTCOME: &str = "INV-TRUTHFUL-UNKNOWN-OUTCOME";
pub const INV_SAFE_RECOVERY: &str = "INV-SAFE-RECOVERY";

pub const ALL_CUSTODY_INVARIANTS: &[&str] = &[
    INV_SINGLE_CUSTODY_OWNER,
    INV_NO_ACK_LOSS_OR_DUPLICATE,
    INV_NO_STALE_GEN_MUTATION,
    INV_TRUTHFUL_UNKNOWN_OUTCOME,
    INV_SAFE_RECOVERY,
];

/// Rings 0–3 from pinned `anomalyco/tear/DETERMINISM.md`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TearDeterminismRing {
    /// OS sandbox, namespaces, Seatbelt/AppContainer, `TZ=UTC`, `LC_ALL=C`.
    Ring0OsSandbox,
    /// In-process native shim (`libtear_det.{so,dylib}` / `tear_det.dll`) reading `TEAR_SHM`.
    Ring1NativeShim,
    /// Unmodified runtime determinism flags (Node/Bun/Swift/Chromium).
    Ring2EngineFlags,
    /// In-host active control (`--schedule`, choice points, fault injection, turn boundaries).
    Ring3InHostControl,
}

/// One declared determinism boundary control item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeterminismBoundaryEntry {
    pub ring: TearDeterminismRing,
    pub domain: String,
    pub mechanism: String,
    pub controlled: bool,
    pub notes: String,
}

/// Explicit pinned Tear boundary declaration separating controlled boundaries,
/// uncontrolled external effects, real exercised SQLite operations, controlled
/// stand-ins, and reference-model expectations.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TearDeterminismBoundary {
    pub upstream_repo: String,
    pub pinned_commit: String,
    pub pinned_cli_version: String,
    pub license: String,
    pub controlled_boundaries: Vec<DeterminismBoundaryEntry>,
    pub uncontrolled_external_effects: Vec<String>,
    pub real_exercised_operations: Vec<String>,
    pub reference_model_expectations: Vec<String>,
    pub external_stand_ins: Vec<String>,
}

impl TearDeterminismBoundary {
    /// Canonical boundary declaration for the Decapod Local SQLite custody pilot.
    ///
    /// Explicitly declares what is controlled in Ring 3 (seeded schedule choices,
    /// isolated disposable SQLite stores, deterministic lease-expiry trigger, and
    /// simulated ack-loss/crash-before-receipt envelopes) and truthfully documents
    /// that Rings 0–2 native `tear` process shims are optional host capabilities
    /// not assumed present when running the in-process Rust pilot.
    pub fn decapod_local_custody_pilot() -> Self {
        Self {
            upstream_repo: TEAR_UPSTREAM_REPO.to_string(),
            pinned_commit: TEAR_PINNED_COMMIT.to_string(),
            pinned_cli_version: TEAR_PINNED_CLI_VERSION.to_string(),
            license: TEAR_LICENSE.to_string(),
            controlled_boundaries: vec![
                DeterminismBoundaryEntry {
                    ring: TearDeterminismRing::Ring0OsSandbox,
                    domain: "filesystem_isolation".to_string(),
                    mechanism: "disposable TempDir per schedule and fresh TempDir per replay".to_string(),
                    controlled: true,
                    notes: "Zero mutation to repository checkout, shared `.decapod/data`, or production credentials.".to_string(),
                },
                DeterminismBoundaryEntry {
                    ring: TearDeterminismRing::Ring1NativeShim,
                    domain: "sqlite_local_persistence".to_string(),
                    mechanism: "real Decapod SQLite store via initialize_todo_db + DbBroker + todo APIs".to_string(),
                    controlled: true,
                    notes: "Single-process sequential schedule execution over disposable Local SQLite; Rings 0–2 native `libtear_det` shim is optional when external pinned `tear` binary is provisioned.".to_string(),
                },
                DeterminismBoundaryEntry {
                    ring: TearDeterminismRing::Ring2EngineFlags,
                    domain: "deterministic_prng_and_canonical_ordering".to_string(),
                    mechanism: "seeded SplitMix64 generator + BTreeSet/BTreeMap canonical ordering".to_string(),
                    controlled: true,
                    notes: "Eliminates HashMap/HashSet iteration drift and ambient OS entropy from schedule generation and shrinking.".to_string(),
                },
                DeterminismBoundaryEntry {
                    ring: TearDeterminismRing::Ring3InHostControl,
                    domain: "operation_interleaving_and_fault_schedule".to_string(),
                    mechanism: "explicit choice-history schedule over claim/renew/expire/reclaim/yield/conditional-complete/retry/reconcile".to_string(),
                    controlled: true,
                    notes: "Captures every schedule choice and supports deterministic delta-debugging minimization and `tpbt1_decapod_` exact replay.".to_string(),
                },
            ],
            uncontrolled_external_effects: Vec::new(),
            real_exercised_operations: vec![
                "src/decapod/core/todo.rs::initialize_todo_db".to_string(),
                "src/decapod/core/todo.rs::claim_task_with_lease".to_string(),
                "src/decapod/core/todo.rs::renew_claim_lease".to_string(),
                "src/decapod/core/todo.rs::yield_claim_lease".to_string(),
                "src/decapod/core/todo.rs::update_status".to_string(),
                "src/decapod/core/todo.rs::get_task".to_string(),
                "src/decapod/core/fleet_coord.rs::lease_allows_reclaim (evaluated inside claim_task_with_lease)".to_string(),
                "SQLite tables tasks, task_owners, events, and request_dedupe (matching src/decapod/core/group_broker.rs schema)".to_string(),
            ],
            reference_model_expectations: vec![
                format!("{INV_SINGLE_CUSTODY_OWNER}: at most one valid active primary custody owner in tasks and task_owners"),
                format!("{INV_NO_ACK_LOSS_OR_DUPLICATE}: conditional completion effect is neither lost nor duplicated across retries"),
                format!("{INV_NO_STALE_GEN_MUTATION}: lease_generation and revision are monotonic; stale-owner renew and stale-revision update_status fail with conflict without mutating SQLite"),
                format!("{INV_TRUTHFUL_UNKNOWN_OUTCOME}: interrupted crash-after-effect preserves UNKNOWN receipt and refuses silent re-execution or payload mismatch"),
                format!("{INV_SAFE_RECOVERY}: authoritative SQLite readback reconciles UNKNOWN truthfully into COMMITTED or NOT_COMMITTED"),
            ],
            external_stand_ins: vec![
                "Controlled stand-in for lease/heartbeat expiry timeout: ages disposable agents.last_seen='1Z' so real claim_task_with_lease exercises is_agent_stale -> force_release_assignment -> lease_lifecycle='reclaimed' without altering production clocks, task-journal integrity, or sleeping".to_string(),
                "Controlled stand-in for transport ack-loss / crash-before-receipt envelope over real SQLite request_dedupe table (does NOT claim hosted Cloud or network verification)".to_string(),
            ],
        }
    }

    /// Fail closed on exact-replay claims whenever uncontrolled external effects
    /// exist or the upstream pin is missing/mismatched.
    pub fn validate_exact_replay_claim(&self) -> Result<(), Vec<String>> {
        let mut reasons = Vec::new();
        if self.pinned_commit != TEAR_PINNED_COMMIT {
            reasons.push(format!(
                "TEAR_UNPINNED_COMMIT: expected {TEAR_PINNED_COMMIT}, got {}",
                self.pinned_commit
            ));
        }
        if self.license != TEAR_LICENSE {
            reasons.push(format!(
                "TEAR_UNEXPECTED_LICENSE: expected {TEAR_LICENSE}, got {}",
                self.license
            ));
        }
        if !self.uncontrolled_external_effects.is_empty() {
            reasons.push(format!(
                "UNCONTROLLED_EXTERNAL_EFFECTS_PRESENT: exact replay refused due to {} uncontrolled effect(s): {}",
                self.uncontrolled_external_effects.len(),
                self.uncontrolled_external_effects.join("; ")
            ));
        }
        if self.controlled_boundaries.is_empty()
            || self.controlled_boundaries.iter().any(|b| !b.controlled)
        {
            reasons.push(
                "INCOMPLETE_DETERMINISM_BOUNDARY: all declared replay boundaries must be controlled"
                    .to_string(),
            );
        }
        if reasons.is_empty() {
            Ok(())
        } else {
            Err(reasons)
        }
    }
}

/// Exact non-conflated assurance disposition for Tear exploration & CLI parsing.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TearAssuranceDisposition {
    /// Bounded exploration completed cleanly with 0 observed counterexamples.
    /// Explicitly NOT universal or exhaustive proof, and NEVER grants readiness.
    BoundedExplorationNoCounterexample,
    /// A real invariant violation was observed, minimized, and bound to a replay token.
    CounterexampleObserved,
    /// Empty output, timeout, missing host coverage, uncontrolled external effects,
    /// zero/unverified trials, or upstream `unknown`/exit 2. NEVER inferred as pass.
    InconclusiveOrUnsupported,
    /// Missing pinned `tear` binary, version mismatch, invalid usage, or runner crash (exit 3).
    InfrastructureOrUsageFailure,
    /// Source candidate SHA, model digest, seed, or scheduler changed since the run.
    StaleOrInapplicable,
}

/// Bounded exploration limits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TearRunBounds {
    pub max_schedules: usize,
    pub max_steps_per_schedule: usize,
    pub max_shrink_trials: usize,
    pub time_budget_ms: u64,
}

impl Default for TearRunBounds {
    fn default() -> Self {
        Self {
            max_schedules: 60,
            max_steps_per_schedule: 16,
            max_shrink_trials: 128,
            time_budget_ms: 120_000,
        }
    }
}

/// Disposable test-only fault hooks for negative controls.
/// Production paths MUST always use `TearFaultInjection::None`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TearFaultInjection {
    #[default]
    None,
    /// Simulates a stale-generation mutation bypassing the revision/generation fence
    /// on the disposable SQLite store (violates `INV-NO-STALE-GEN-MUTATION`).
    BypassStaleGenerationFence,
    /// Simulates an unfenced concurrent claim inserting a second active primary owner
    /// into `task_owners` on the disposable SQLite store (violates `INV-SINGLE-CUSTODY-OWNER`).
    AllowDuplicateCustodyOwner,
    /// Simulates dropping the `UNKNOWN` dedupe receipt on crash so a retry re-executes
    /// the conditional completion (violates `INV-TRUTHFUL-UNKNOWN-OUTCOME` /
    /// `INV-NO-ACK-LOSS-OR-DUPLICATE`).
    DropUnknownReceiptOnCrash,
}

/// Full configuration for a Tear exploration run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TearExplorationConfig {
    pub scope: String,
    pub candidate_sha: String,
    pub model_digest: String,
    pub seed: u64,
    pub scheduler: String,
    pub bounds: TearRunBounds,
    pub boundary: TearDeterminismBoundary,
    pub fault_injection: TearFaultInjection,
}

impl TearExplorationConfig {
    pub fn canonical_custody_pilot(candidate_sha: impl Into<String>, seed: u64) -> Self {
        Self {
            scope: "repository_local_custody_claim_renew_expire_reclaim_receipt".to_string(),
            candidate_sha: candidate_sha.into(),
            model_digest: compute_custody_model_digest(),
            seed,
            scheduler: "seeded-splitmix64-custody-v1".to_string(),
            bounds: TearRunBounds::default(),
            boundary: TearDeterminismBoundary::decapod_local_custody_pilot(),
            fault_injection: TearFaultInjection::None,
        }
    }
}

/// Delivery mode for conditional completion mutations.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
    NormalAck,
    LoseAckAfterCommit,
    CrashAfterEffectBeforeReceipt,
}

/// Model-driven operations exercised against Decapod's real Local SQLite custody store.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum TearOperation {
    Claim {
        actor: String,
        lease_seconds: u64,
    },
    Renew {
        actor: String,
        lease_seconds: u64,
    },
    ExpireLease,
    Reclaim {
        actor: String,
        lease_seconds: u64,
    },
    Yield {
        actor: String,
    },
    ConditionalComplete {
        actor: String,
        use_stale_revision: bool,
        request_id: String,
        payload_tag: String,
        delivery: DeliveryMode,
    },
    RetryRequest {
        actor: String,
        request_id: String,
        payload_tag: String,
    },
    ReconcileUnknown {
        actor: String,
        request_id: String,
    },
    StaleGenerationAttempt {
        actor: String,
    },
    DuplicateObservationReadback {
        actor: String,
    },
}

impl TearOperation {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Claim { .. } => "claim",
            Self::Renew { .. } => "renew",
            Self::ExpireLease => "expire_lease",
            Self::Reclaim { .. } => "reclaim",
            Self::Yield { .. } => "yield",
            Self::ConditionalComplete { .. } => "conditional_complete",
            Self::RetryRequest { .. } => "retry_request",
            Self::ReconcileUnknown { .. } => "reconcile_unknown",
            Self::StaleGenerationAttempt { .. } => "stale_generation_attempt",
            Self::DuplicateObservationReadback { .. } => "duplicate_observation_readback",
        }
    }
}

/// Explicitly distinguishes real persisted SQLite API calls from controlled stand-ins.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExercisedSurface {
    RealSqliteTodoApi,
    RealSqliteReceiptStore,
    ControlledStandIn,
}

/// Independent SQLite readback of persisted task custody, ownership, events, and receipts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PersistedCustodySnapshot {
    pub task_id: String,
    pub status: String,
    pub assigned_to: String,
    pub lease_generation: u32,
    pub lease_lifecycle: String,
    pub revision: i64,
    pub primary_owner_rows: Vec<String>,
    pub done_event_count: usize,
    pub committed_receipt_count: usize,
    pub unknown_receipt_count: usize,
    pub total_event_count: usize,
}

impl PersistedCustodySnapshot {
    fn state_fingerprint(&self) -> String {
        format!(
            "{}|{}|g={}|l={}|r={}|p={}|d={}|c={}|u={}",
            self.status,
            self.assigned_to,
            self.lease_generation,
            self.lease_lifecycle,
            self.revision,
            self.primary_owner_rows.join(","),
            self.done_event_count,
            self.committed_receipt_count,
            self.unknown_receipt_count
        )
    }
}

/// Single executed transition with exact before/after persisted SQLite snapshots.
#[derive(Debug, Clone, Serialize)]
pub struct TearTransitionRecord {
    pub step_index: usize,
    pub operation: TearOperation,
    pub exercised_surface: ExercisedSurface,
    pub outcome_status: String,
    pub before: PersistedCustodySnapshot,
    pub after: PersistedCustodySnapshot,
}

/// Complete trace of one explored deterministic schedule.
#[derive(Debug, Clone)]
pub struct TearScheduleTrace {
    pub schedule_index: usize,
    pub seed: u64,
    pub choice_history: Vec<u64>,
    pub operations: Vec<TearOperation>,
    pub transitions: Vec<TearTransitionRecord>,
}

/// Canonical exact-replay token preserving all replay inputs and integrity digest.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TearReplayToken {
    pub token: String,
    pub schema_version: String,
    pub seed: u64,
    pub scheduler: String,
    pub model_digest: String,
    pub candidate_sha: String,
    pub bounds: TearRunBounds,
    pub fault_injection: TearFaultInjection,
    pub choice_history: Vec<u64>,
    pub minimized_operations: Vec<TearOperation>,
    pub digest_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ReplayTokenPayload {
    schema_version: String,
    seed: u64,
    scheduler: String,
    model_digest: String,
    candidate_sha: String,
    bounds: TearRunBounds,
    fault_injection: TearFaultInjection,
    choice_history: Vec<u64>,
    minimized_operations: Vec<TearOperation>,
}

impl TearReplayToken {
    pub fn build(
        config: &TearExplorationConfig,
        choice_history: Vec<u64>,
        minimized_operations: Vec<TearOperation>,
    ) -> Result<Self, String> {
        let payload = ReplayTokenPayload {
            schema_version: TEAR_PILOT_SCHEMA.to_string(),
            seed: config.seed,
            scheduler: config.scheduler.clone(),
            model_digest: config.model_digest.clone(),
            candidate_sha: config.candidate_sha.clone(),
            bounds: config.bounds.clone(),
            fault_injection: config.fault_injection,
            choice_history: choice_history.clone(),
            minimized_operations: minimized_operations.clone(),
        };
        let encoded_json =
            serde_json::to_vec(&payload).map_err(|e| format!("replay token encode error: {e}"))?;
        let digest_sha256 = sha256_hex(&encoded_json);
        let hex_payload = hex_encode(&encoded_json);
        let token = format!(
            "{TEAR_PILOT_TOKEN_PREFIX}{hex_payload}.{}",
            &digest_sha256[..16]
        );
        Ok(Self {
            token,
            schema_version: payload.schema_version,
            seed: payload.seed,
            scheduler: payload.scheduler,
            model_digest: payload.model_digest,
            candidate_sha: payload.candidate_sha,
            bounds: payload.bounds,
            fault_injection: payload.fault_injection,
            choice_history,
            minimized_operations,
            digest_sha256,
        })
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(TEAR_PILOT_TOKEN_PREFIX)
            .ok_or_else(|| {
                format!("invalid replay token prefix: expected '{TEAR_PILOT_TOKEN_PREFIX}'")
            })?;
        let (hex_payload, short_digest) = body.rsplit_once('.').ok_or_else(|| {
            "invalid replay token: missing integrity digest separator".to_string()
        })?;
        let bytes = hex_decode(hex_payload)?;
        let digest_sha256 = sha256_hex(&bytes);
        if &digest_sha256[..16] != short_digest {
            return Err(format!(
                "replay token integrity mismatch: expected {}, got {}",
                &digest_sha256[..16],
                short_digest
            ));
        }
        let payload: ReplayTokenPayload = serde_json::from_slice(&bytes)
            .map_err(|e| format!("replay token JSON decode error: {e}"))?;
        if payload.schema_version != TEAR_PILOT_SCHEMA {
            return Err(format!(
                "unsupported replay token schema_version: {}",
                payload.schema_version
            ));
        }
        Ok(Self {
            token: trimmed.to_string(),
            schema_version: payload.schema_version,
            seed: payload.seed,
            scheduler: payload.scheduler,
            model_digest: payload.model_digest,
            candidate_sha: payload.candidate_sha,
            bounds: payload.bounds,
            fault_injection: payload.fault_injection,
            choice_history: payload.choice_history,
            minimized_operations: payload.minimized_operations,
            digest_sha256,
        })
    }
}

/// Preserved minimized counterexample with exact SQLite before/after state and replay token.
#[derive(Debug, Clone, Serialize)]
pub struct TearCounterexample {
    pub violated_invariant_id: String,
    pub violation_detail: String,
    pub original_step_count: usize,
    pub minimized_step_count: usize,
    pub shrink_trials: usize,
    pub minimized_operations: Vec<TearOperation>,
    pub before_state: PersistedCustodySnapshot,
    pub after_state: PersistedCustodySnapshot,
    pub replay_token: TearReplayToken,
    pub reproduced_on_fresh_replay: bool,
}

/// Quantified bounded exploration metrics for comparison against `#2174`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TearCoverageMetrics {
    pub schedules_explored: usize,
    pub transitions_executed: usize,
    pub reached_states: usize,
    pub distinct_operation_kinds: Vec<String>,
    pub distinct_invariants_checked: Vec<String>,
    pub duration_ms: u64,
    pub evidence_bytes: usize,
}

/// Top-level versioned Tear exploration evidence record.
#[derive(Debug, Clone, Serialize)]
pub struct TearExplorationResult {
    pub schema: String,
    pub disposition: TearAssuranceDisposition,
    /// Always `false`: deterministic bounded exploration is never universal proof.
    pub is_exhaustive_proof: bool,
    /// Always `false`: verification pilot never grants validation/publication readiness.
    pub grants_validation_readiness: bool,
    pub scope: String,
    pub candidate_sha: String,
    pub model_digest: String,
    pub provider_name: String,
    pub provider_pinned_commit: String,
    pub provider_version: String,
    pub seed: u64,
    pub scheduler: String,
    pub run_bounds: TearRunBounds,
    pub boundary: TearDeterminismBoundary,
    pub coverage: TearCoverageMetrics,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<TearCounterexample>,
    #[serde(default)]
    pub rejection_reasons: Vec<String>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
}

/// Result of optional external `tear` CLI binary discovery (fail-closed, zero auto-download).
#[derive(Debug, Clone)]
pub struct TearCliDiscovery {
    pub available: bool,
    pub executable_path: Option<PathBuf>,
    pub observed_version: Option<String>,
    pub pinned_version: String,
    pub pinned_commit: String,
    pub disposition: TearAssuranceDisposition,
    pub reason: String,
}

/// Compute a deterministic SHA-256 digest of the canonical custody model definition
/// and invariants so any model change invalidates prior Tear exploration results.
pub fn compute_custody_model_digest() -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"decapod.tear-custody-model.v1\0");
    hasher.update(TEAR_PINNED_COMMIT.as_bytes());
    hasher.update(b"\0");
    for inv in ALL_CUSTODY_INVARIANTS {
        hasher.update(inv.as_bytes());
        hasher.update(b"\0");
    }
    hasher.update(
        b"ops:claim,renew,expire_lease,reclaim,yield,conditional_complete,retry_request,reconcile_unknown,stale_generation_attempt,duplicate_observation_readback",
    );
    format!("{:x}", hasher.finalize())
}

/// Discover an optional pinned `tear` CLI binary without ever downloading or running
/// an unpinned installer. Fails closed with `InfrastructureOrUsageFailure` if missing
/// or if its reported version does not match `TEAR_PINNED_CLI_VERSION`.
pub fn discover_tear_capability(explicit_bin: Option<&Path>) -> TearCliDiscovery {
    let candidate = explicit_bin
        .map(PathBuf::from)
        .or_else(|| find_binary_on_path("tear"));

    let Some(path) = candidate else {
        return TearCliDiscovery {
            available: false,
            executable_path: None,
            observed_version: None,
            pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
            pinned_commit: TEAR_PINNED_COMMIT.to_string(),
            disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
            reason: "TEAR_BINARY_MISSING: optional pinned `tear` CLI binary is not installed on this host (no auto-install permitted)".to_string(),
        };
    };

    if !path.is_file() {
        return TearCliDiscovery {
            available: false,
            executable_path: Some(path),
            observed_version: None,
            pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
            pinned_commit: TEAR_PINNED_COMMIT.to_string(),
            disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
            reason: "TEAR_BINARY_NOT_FOUND: configured `tear` executable path does not exist"
                .to_string(),
        };
    }

    let output = match Command::new(&path).arg("--version").output() {
        Ok(out) => out,
        Err(err) => {
            return TearCliDiscovery {
                available: false,
                executable_path: Some(path),
                observed_version: None,
                pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
                pinned_commit: TEAR_PINNED_COMMIT.to_string(),
                disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
                reason: format!("TEAR_BINARY_EXEC_ERROR: failed to run `tear --version`: {err}"),
            };
        }
    };

    if !output.status.success() {
        return TearCliDiscovery {
            available: false,
            executable_path: Some(path),
            observed_version: None,
            pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
            pinned_commit: TEAR_PINNED_COMMIT.to_string(),
            disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
            reason: format!(
                "TEAR_BINARY_VERSION_EXIT_NONZERO: `tear --version` exited with {:?}",
                output.status.code()
            ),
        };
    }

    let observed = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let expected = format!("tear {TEAR_PINNED_CLI_VERSION}");
    if observed != expected {
        return TearCliDiscovery {
            available: false,
            executable_path: Some(path),
            observed_version: Some(observed.clone()),
            pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
            pinned_commit: TEAR_PINNED_COMMIT.to_string(),
            disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
            reason: format!(
                "TEAR_BINARY_UNPINNED_VERSION: expected `{expected}`, observed `{observed}`"
            ),
        };
    }

    TearCliDiscovery {
        available: true,
        executable_path: Some(path),
        observed_version: Some(observed),
        pinned_version: TEAR_PINNED_CLI_VERSION.to_string(),
        pinned_commit: TEAR_PINNED_COMMIT.to_string(),
        disposition: TearAssuranceDisposition::BoundedExplorationNoCounterexample,
        reason: "TEAR_BINARY_PINNED_AVAILABLE".to_string(),
    }
}

/// Translate pinned upstream `tear test --json` exit codes and stdout/stderr into
/// Decapod's non-conflated `TearAssuranceDisposition`.
///
/// Upstream `anomalyco/tear` (`crates/tear-cli/src/output.rs`) exit codes:
/// - `0` => `pass` (only admitted as `BoundedExplorationNoCounterexample` when non-empty
///   JSON confirms `verdict == "pass"`, `trials > 0`, no timeout, and zero uncontrolled effects)
/// - `1` => `fail` (`CounterexampleObserved` when counterexample/failure details are present)
/// - `2` => `unknown` / `BOUNDED` (`InconclusiveOrUnsupported`)
/// - `3` => `error` (`InfrastructureOrUsageFailure`)
pub fn parse_tear_cli_output(
    exit_code: Option<i32>,
    timed_out: bool,
    stdout: &str,
    stderr: &str,
    boundary: &TearDeterminismBoundary,
) -> (TearAssuranceDisposition, Vec<String>) {
    if timed_out {
        return (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            vec![
                "TEAR_EXPLORATION_TIMED_OUT: timed-out exploration is never inferred as pass"
                    .to_string(),
            ],
        );
    }

    if let Err(boundary_reasons) = boundary.validate_exact_replay_claim() {
        return (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            boundary_reasons,
        );
    }

    let Some(code) = exit_code else {
        return (
            TearAssuranceDisposition::InfrastructureOrUsageFailure,
            vec!["TEAR_PROCESS_SIGNALED: tear process terminated without exit code".to_string()],
        );
    };

    if code == 3 {
        let detail = stderr.trim();
        return (
            TearAssuranceDisposition::InfrastructureOrUsageFailure,
            vec![format!(
                "TEAR_USAGE_OR_INFRA_ERROR (exit 3){}",
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            )],
        );
    }

    if stdout.trim().is_empty() {
        return (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            vec![
                "TEAR_EMPTY_OUTPUT: empty stdout cannot establish bounded exploration success"
                    .to_string(),
            ],
        );
    }

    let parsed: serde_json::Value = match serde_json::from_str(stdout) {
        Ok(v) => v,
        Err(err) => {
            return (
                TearAssuranceDisposition::InconclusiveOrUnsupported,
                vec![format!("TEAR_MALFORMED_JSON_OUTPUT: {err}")],
            );
        }
    };

    let verdict = parsed.get("verdict").and_then(|v| v.as_str()).unwrap_or("");
    let trials = parsed
        .get("runs")
        .or_else(|| parsed.get("trials"))
        .or_else(|| parsed.get("schedules_explored"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    match (code, verdict) {
        (0, "pass") => {
            if trials == 0 {
                (
                    TearAssuranceDisposition::InconclusiveOrUnsupported,
                    vec!["TEAR_UNVERIFIED_OR_ZERO_TRIALS: exit 0 with zero executed trials fails closed".to_string()],
                )
            } else {
                (
                    TearAssuranceDisposition::BoundedExplorationNoCounterexample,
                    Vec::new(),
                )
            }
        }
        (1, "fail") => {
            let has_failure_detail = parsed.get("counterexample").is_some()
                || parsed.get("failure").is_some()
                || parsed.get("replay_token").is_some()
                || parsed
                    .get("failures")
                    .and_then(|v| v.as_array())
                    .is_some_and(|arr| !arr.is_empty());
            if has_failure_detail {
                (TearAssuranceDisposition::CounterexampleObserved, Vec::new())
            } else {
                (
                    TearAssuranceDisposition::InconclusiveOrUnsupported,
                    vec!["TEAR_FAIL_WITHOUT_COUNTEREXAMPLE: exit 1 lacked failure/counterexample evidence".to_string()],
                )
            }
        }
        (2, "unknown") | (2, _) | (_, "unknown") => (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            vec![format!(
                "TEAR_INCONCLUSIVE_OR_BOUNDED (exit {code}, verdict '{verdict}')"
            )],
        ),
        (_, "error") => (
            TearAssuranceDisposition::InfrastructureOrUsageFailure,
            vec![format!("TEAR_REPORTED_ERROR (exit {code})")],
        ),
        _ => (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            vec![format!(
                "TEAR_UNRECOGNIZED_EXIT_VERDICT: exit={code}, verdict='{verdict}'"
            )],
        ),
    }
}

/// Fail closed to `StaleOrInapplicable` whenever candidate SHA, model digest,
/// seed, or scheduler has changed since the exploration result was produced.
pub fn evaluate_result_freshness(
    result: &TearExplorationResult,
    current_candidate_sha: &str,
    current_model_digest: &str,
    current_seed: u64,
    current_scheduler: &str,
) -> (TearAssuranceDisposition, Vec<String>) {
    let mut drift = Vec::new();
    if result.candidate_sha != current_candidate_sha {
        drift.push(format!(
            "CANDIDATE_SHA_DRIFT: recorded={}, current={current_candidate_sha}",
            result.candidate_sha
        ));
    }
    if result.model_digest != current_model_digest {
        drift.push(format!(
            "MODEL_DIGEST_DRIFT: recorded={}, current={current_model_digest}",
            result.model_digest
        ));
    }
    if result.seed != current_seed {
        drift.push(format!(
            "SEED_DRIFT: recorded={}, current={current_seed}",
            result.seed
        ));
    }
    if result.scheduler != current_scheduler {
        drift.push(format!(
            "SCHEDULER_DRIFT: recorded={}, current={current_scheduler}",
            result.scheduler
        ));
    }
    if !drift.is_empty() {
        return (TearAssuranceDisposition::StaleOrInapplicable, drift);
    }
    (result.disposition, result.rejection_reasons.clone())
}

/// Run bounded deterministic model-driven exploration over Decapod's REAL Local
/// SQLite custody implementation (`claim/renew/expire/reclaim/yield` + conditional
/// completion + `request_dedupe` receipt reconciliation).
///
/// If an invariant violation is discovered, deterministically minimizes the failing
/// operation trace, emits a canonical `TearReplayToken`, and verifies exact replay
/// in a fresh isolated disposable store.
pub fn run_custody_exploration(config: &TearExplorationConfig) -> TearExplorationResult {
    let started = Instant::now();

    if let Err(reasons) = config.boundary.validate_exact_replay_claim() {
        return build_non_pass_result(
            config,
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            TearCoverageMetrics {
                duration_ms: started.elapsed().as_millis() as u64,
                ..TearCoverageMetrics::default()
            },
            reasons,
        );
    }

    if config.bounds.max_schedules == 0 || config.bounds.max_steps_per_schedule == 0 {
        return build_non_pass_result(
            config,
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            TearCoverageMetrics {
                duration_ms: started.elapsed().as_millis() as u64,
                ..TearCoverageMetrics::default()
            },
            vec![
                "TEAR_ZERO_BOUNDS: max_schedules and max_steps_per_schedule must be > 0"
                    .to_string(),
            ],
        );
    }

    let template_dir = match create_initialized_template_store() {
        Ok(dir) => dir,
        Err(err) => {
            return build_non_pass_result(
                config,
                TearAssuranceDisposition::InfrastructureOrUsageFailure,
                TearCoverageMetrics {
                    duration_ms: started.elapsed().as_millis() as u64,
                    ..TearCoverageMetrics::default()
                },
                vec![format!("TEAR_TEMPLATE_INIT_ERROR: {err}")],
            );
        }
    };
    let template_db_path = todo_db_path(&template_dir.path().join(".decapod/data"));

    let mut reached_states = BTreeSet::new();
    let mut distinct_ops = BTreeSet::new();
    let mut schedules_explored = 0usize;
    let mut transitions_executed = 0usize;

    for schedule_idx in 0..config.bounds.max_schedules {
        if config.bounds.time_budget_ms > 0
            && (started.elapsed().as_millis() as u64) >= config.bounds.time_budget_ms
        {
            let mut coverage = TearCoverageMetrics {
                schedules_explored,
                transitions_executed,
                reached_states: reached_states.len(),
                distinct_operation_kinds: distinct_ops.into_iter().collect(),
                distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                duration_ms: started.elapsed().as_millis() as u64,
                evidence_bytes: 0,
            };
            let mut result = build_non_pass_result(
                config,
                TearAssuranceDisposition::InconclusiveOrUnsupported,
                coverage.clone(),
                vec![format!(
                    "TEAR_TIME_BUDGET_EXCEEDED: stopped at schedule {schedule_idx}/{} after {}ms",
                    config.bounds.max_schedules, coverage.duration_ms
                )],
            );
            coverage.evidence_bytes = estimate_evidence_bytes(&result);
            result.coverage = coverage;
            return result;
        }

        let schedule_seed = derive_schedule_seed(config.seed, schedule_idx as u64);
        let (choice_history, ops) = generate_schedule_operations(
            schedule_seed,
            schedule_idx,
            config.bounds.max_steps_per_schedule,
        );

        match execute_operation_sequence(&ops, config.fault_injection, Some(&template_db_path)) {
            Ok(exec_outcome) => {
                schedules_explored += 1;
                transitions_executed += exec_outcome.transitions.len();
                for tr in &exec_outcome.transitions {
                    distinct_ops.insert(tr.operation.kind_name().to_string());
                    reached_states.insert(tr.before.state_fingerprint());
                    reached_states.insert(tr.after.state_fingerprint());
                }

                if let Some(violation) = exec_outcome.violation {
                    let failing_prefix = ops[..=violation.failing_step_index].to_vec();
                    let (minimized_ops, shrink_trials, min_violation) = minimize_failing_sequence(
                        &failing_prefix,
                        config.fault_injection,
                        &violation.invariant_id,
                        config.bounds.max_shrink_trials,
                        Some(&template_db_path),
                    );
                    let final_violation = min_violation.unwrap_or(violation);
                    let replay_token =
                        match TearReplayToken::build(config, choice_history, minimized_ops.clone())
                        {
                            Ok(tok) => tok,
                            Err(err) => {
                                return build_non_pass_result(
                                    config,
                                    TearAssuranceDisposition::InfrastructureOrUsageFailure,
                                    TearCoverageMetrics {
                                        schedules_explored,
                                        transitions_executed,
                                        reached_states: reached_states.len(),
                                        distinct_operation_kinds: distinct_ops
                                            .into_iter()
                                            .collect(),
                                        distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
                                            .iter()
                                            .map(|s| (*s).to_string())
                                            .collect(),
                                        duration_ms: started.elapsed().as_millis() as u64,
                                        evidence_bytes: 0,
                                    },
                                    vec![err],
                                );
                            }
                        };

                    // Independently verify exact replay in a fresh isolated disposable store.
                    let replay_check = replay_from_token(&replay_token.token, &config.boundary);
                    let reproduced_on_fresh_replay = replay_check.as_ref().is_ok_and(|res| {
                        res.disposition == TearAssuranceDisposition::CounterexampleObserved
                            && res.counterexample.as_ref().is_some_and(|ce| {
                                ce.violated_invariant_id == final_violation.invariant_id
                            })
                    });

                    let counterexample = TearCounterexample {
                        violated_invariant_id: final_violation.invariant_id,
                        violation_detail: final_violation.detail,
                        original_step_count: failing_prefix.len(),
                        minimized_step_count: minimized_ops.len(),
                        shrink_trials,
                        minimized_operations: minimized_ops,
                        before_state: final_violation.before_state,
                        after_state: final_violation.after_state,
                        replay_token: replay_token.clone(),
                        reproduced_on_fresh_replay,
                    };

                    let mut coverage = TearCoverageMetrics {
                        schedules_explored,
                        transitions_executed,
                        reached_states: reached_states.len(),
                        distinct_operation_kinds: distinct_ops.into_iter().collect(),
                        distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
                            .iter()
                            .map(|s| (*s).to_string())
                            .collect(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        evidence_bytes: 0,
                    };

                    let mut result = TearExplorationResult {
                        schema: TEAR_PILOT_SCHEMA.to_string(),
                        disposition: TearAssuranceDisposition::CounterexampleObserved,
                        is_exhaustive_proof: false,
                        grants_validation_readiness: false,
                        scope: config.scope.clone(),
                        candidate_sha: config.candidate_sha.clone(),
                        model_digest: config.model_digest.clone(),
                        provider_name: "anomalyco/tear".to_string(),
                        provider_pinned_commit: TEAR_PINNED_COMMIT.to_string(),
                        provider_version: TEAR_PINNED_CLI_VERSION.to_string(),
                        seed: config.seed,
                        scheduler: config.scheduler.clone(),
                        run_bounds: config.bounds.clone(),
                        boundary: config.boundary.clone(),
                        coverage: coverage.clone(),
                        counterexample: Some(counterexample),
                        rejection_reasons: Vec::new(),
                        evidence_refs: vec![
                            format!("replay_token:{}", replay_token.digest_sha256),
                            format!("schedule:{schedule_idx}"),
                        ],
                    };
                    coverage.evidence_bytes = estimate_evidence_bytes(&result);
                    result.coverage = coverage;
                    return result;
                }
            }
            Err(infra_err) => {
                return build_non_pass_result(
                    config,
                    TearAssuranceDisposition::InfrastructureOrUsageFailure,
                    TearCoverageMetrics {
                        schedules_explored,
                        transitions_executed,
                        reached_states: reached_states.len(),
                        distinct_operation_kinds: distinct_ops.into_iter().collect(),
                        distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
                            .iter()
                            .map(|s| (*s).to_string())
                            .collect(),
                        duration_ms: started.elapsed().as_millis() as u64,
                        evidence_bytes: 0,
                    },
                    vec![format!("TEAR_STORE_EXECUTION_ERROR: {infra_err}")],
                );
            }
        }
    }

    let mut coverage = TearCoverageMetrics {
        schedules_explored,
        transitions_executed,
        reached_states: reached_states.len(),
        distinct_operation_kinds: distinct_ops.into_iter().collect(),
        distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        duration_ms: started.elapsed().as_millis() as u64,
        evidence_bytes: 0,
    };

    let mut result = TearExplorationResult {
        schema: TEAR_PILOT_SCHEMA.to_string(),
        disposition: TearAssuranceDisposition::BoundedExplorationNoCounterexample,
        is_exhaustive_proof: false,
        grants_validation_readiness: false,
        scope: config.scope.clone(),
        candidate_sha: config.candidate_sha.clone(),
        model_digest: config.model_digest.clone(),
        provider_name: "anomalyco/tear".to_string(),
        provider_pinned_commit: TEAR_PINNED_COMMIT.to_string(),
        provider_version: TEAR_PINNED_CLI_VERSION.to_string(),
        seed: config.seed,
        scheduler: config.scheduler.clone(),
        run_bounds: config.bounds.clone(),
        boundary: config.boundary.clone(),
        coverage: coverage.clone(),
        counterexample: None,
        rejection_reasons: Vec::new(),
        evidence_refs: vec![format!(
            "bounded_exploration:seed={}:schedules={}:transitions={}",
            config.seed, coverage.schedules_explored, coverage.transitions_executed
        )],
    };
    coverage.evidence_bytes = estimate_evidence_bytes(&result);
    result.coverage = coverage;
    result
}

/// Deterministically replay a `tpbt1_decapod_` replay token inside a brand-new
/// isolated disposable SQLite store.
pub fn replay_from_token(
    raw_token: &str,
    boundary: &TearDeterminismBoundary,
) -> Result<TearExplorationResult, String> {
    let started = Instant::now();
    let token = TearReplayToken::decode(raw_token)?;
    let config = TearExplorationConfig {
        scope: "repository_local_custody_exact_replay".to_string(),
        candidate_sha: token.candidate_sha.clone(),
        model_digest: token.model_digest.clone(),
        seed: token.seed,
        scheduler: token.scheduler.clone(),
        bounds: token.bounds.clone(),
        boundary: boundary.clone(),
        fault_injection: token.fault_injection,
    };

    if let Err(reasons) = boundary.validate_exact_replay_claim() {
        return Ok(build_non_pass_result(
            &config,
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            TearCoverageMetrics {
                duration_ms: started.elapsed().as_millis() as u64,
                ..TearCoverageMetrics::default()
            },
            reasons,
        ));
    }

    let exec_outcome =
        execute_operation_sequence(&token.minimized_operations, token.fault_injection, None)?;
    let mut reached_states = BTreeSet::new();
    let mut distinct_ops = BTreeSet::new();
    for tr in &exec_outcome.transitions {
        distinct_ops.insert(tr.operation.kind_name().to_string());
        reached_states.insert(tr.before.state_fingerprint());
        reached_states.insert(tr.after.state_fingerprint());
    }

    let mut coverage = TearCoverageMetrics {
        schedules_explored: 1,
        transitions_executed: exec_outcome.transitions.len(),
        reached_states: reached_states.len(),
        distinct_operation_kinds: distinct_ops.into_iter().collect(),
        distinct_invariants_checked: ALL_CUSTODY_INVARIANTS
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        duration_ms: started.elapsed().as_millis() as u64,
        evidence_bytes: 0,
    };

    let (disposition, counterexample, rejection_reasons) = match exec_outcome.violation {
        Some(v) => (
            TearAssuranceDisposition::CounterexampleObserved,
            Some(TearCounterexample {
                violated_invariant_id: v.invariant_id,
                violation_detail: v.detail,
                original_step_count: token.minimized_operations.len(),
                minimized_step_count: token.minimized_operations.len(),
                shrink_trials: 0,
                minimized_operations: token.minimized_operations.clone(),
                before_state: v.before_state,
                after_state: v.after_state,
                replay_token: token.clone(),
                reproduced_on_fresh_replay: true,
            }),
            Vec::new(),
        ),
        None => (
            TearAssuranceDisposition::InconclusiveOrUnsupported,
            None,
            vec!["TEAR_REPLAY_DID_NOT_REPRODUCE: replay token passed without reproducing counterexample".to_string()],
        ),
    };

    let mut result = TearExplorationResult {
        schema: TEAR_PILOT_SCHEMA.to_string(),
        disposition,
        is_exhaustive_proof: false,
        grants_validation_readiness: false,
        scope: config.scope,
        candidate_sha: config.candidate_sha,
        model_digest: config.model_digest,
        provider_name: "anomalyco/tear".to_string(),
        provider_pinned_commit: TEAR_PINNED_COMMIT.to_string(),
        provider_version: TEAR_PINNED_CLI_VERSION.to_string(),
        seed: config.seed,
        scheduler: config.scheduler,
        run_bounds: config.bounds,
        boundary: config.boundary,
        coverage: coverage.clone(),
        counterexample,
        rejection_reasons,
        evidence_refs: vec![format!("exact_replay:{}", token.digest_sha256)],
    };
    coverage.evidence_bytes = estimate_evidence_bytes(&result);
    result.coverage = coverage;
    Ok(result)
}

fn estimate_evidence_bytes(result: &TearExplorationResult) -> usize {
    let mut total = result.schema.len()
        + result.scope.len()
        + result.candidate_sha.len()
        + result.model_digest.len()
        + result.provider_name.len()
        + result.provider_pinned_commit.len()
        + result.provider_version.len()
        + result.scheduler.len()
        + 256;
    for b in &result.boundary.controlled_boundaries {
        total += b.domain.len() + b.mechanism.len() + b.notes.len() + 32;
    }
    for s in result
        .boundary
        .uncontrolled_external_effects
        .iter()
        .chain(&result.boundary.real_exercised_operations)
        .chain(&result.boundary.reference_model_expectations)
        .chain(&result.boundary.external_stand_ins)
        .chain(&result.coverage.distinct_operation_kinds)
        .chain(&result.coverage.distinct_invariants_checked)
        .chain(&result.rejection_reasons)
        .chain(&result.evidence_refs)
    {
        total += s.len() + 8;
    }
    if let Some(ref cx) = result.counterexample {
        total += cx.violated_invariant_id.len()
            + cx.violation_detail.len()
            + cx.replay_token.token.len()
            + cx.replay_token.digest_sha256.len()
            + cx.minimized_operations.len() * 48
            + 128;
    }
    total
}

// ============================================================================
// Internal deterministic PRNG, schedule generator, real SQLite executor,
// invariant checker, and deterministic counterexample minimizer.
// ============================================================================

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn choose(&mut self, upper_exclusive: usize) -> usize {
        if upper_exclusive <= 1 {
            return 0;
        }
        (self.next_u64() % (upper_exclusive as u64)) as usize
    }
}

fn derive_schedule_seed(base_seed: u64, schedule_idx: u64) -> u64 {
    let mut rng = SplitMix64::new(base_seed ^ schedule_idx.wrapping_mul(0x517c_c1b7_2722_0a95));
    rng.next_u64()
}

fn generate_schedule_operations(
    schedule_seed: u64,
    schedule_idx: usize,
    max_steps: usize,
) -> (Vec<u64>, Vec<TearOperation>) {
    let actors = ["agent-alpha", "agent-beta", "agent-gamma"];
    let mut rng = SplitMix64::new(schedule_seed);
    let mut choices = Vec::with_capacity(max_steps);
    let mut ops = Vec::with_capacity(max_steps);

    // Seed first few schedules with canonical high-signal lifecycle patterns so even
    // small bounded runs cover ordinary lifecycle, contention, expiry+reclaim, stale
    // generation fencing, ack loss, and crash-before-receipt recovery deterministically.
    match schedule_idx {
        0 => {
            let scripted = vec![
                TearOperation::Claim {
                    actor: "agent-alpha".into(),
                    lease_seconds: 600,
                },
                TearOperation::Renew {
                    actor: "agent-alpha".into(),
                    lease_seconds: 600,
                },
                TearOperation::Claim {
                    actor: "agent-beta".into(),
                    lease_seconds: 600,
                },
                TearOperation::DuplicateObservationReadback {
                    actor: "agent-beta".into(),
                },
                TearOperation::ConditionalComplete {
                    actor: "agent-alpha".into(),
                    use_stale_revision: false,
                    request_id: "req-s0-done".into(),
                    payload_tag: "done-v1".into(),
                    delivery: DeliveryMode::LoseAckAfterCommit,
                },
                TearOperation::RetryRequest {
                    actor: "agent-alpha".into(),
                    request_id: "req-s0-done".into(),
                    payload_tag: "done-v1".into(),
                },
                TearOperation::RetryRequest {
                    actor: "agent-alpha".into(),
                    request_id: "req-s0-done".into(),
                    payload_tag: "tampered-v2".into(),
                },
            ];
            for (i, op) in scripted.into_iter().take(max_steps).enumerate() {
                choices.push(i as u64);
                ops.push(op);
            }
            return (choices, ops);
        }
        1 => {
            let scripted = vec![
                TearOperation::Claim {
                    actor: "agent-alpha".into(),
                    lease_seconds: 600,
                },
                TearOperation::ExpireLease,
                TearOperation::Reclaim {
                    actor: "agent-beta".into(),
                    lease_seconds: 600,
                },
                TearOperation::StaleGenerationAttempt {
                    actor: "agent-alpha".into(),
                },
                TearOperation::Renew {
                    actor: "agent-beta".into(),
                    lease_seconds: 600,
                },
                TearOperation::ConditionalComplete {
                    actor: "agent-beta".into(),
                    use_stale_revision: false,
                    request_id: "req-s1-crash".into(),
                    payload_tag: "done-v1".into(),
                    delivery: DeliveryMode::CrashAfterEffectBeforeReceipt,
                },
                TearOperation::RetryRequest {
                    actor: "agent-beta".into(),
                    request_id: "req-s1-crash".into(),
                    payload_tag: "done-v1".into(),
                },
                TearOperation::ReconcileUnknown {
                    actor: "agent-beta".into(),
                    request_id: "req-s1-crash".into(),
                },
                TearOperation::RetryRequest {
                    actor: "agent-beta".into(),
                    request_id: "req-s1-crash".into(),
                    payload_tag: "done-v1".into(),
                },
            ];
            for (i, op) in scripted.into_iter().take(max_steps).enumerate() {
                choices.push(100 + i as u64);
                ops.push(op);
            }
            return (choices, ops);
        }
        2 => {
            let scripted = vec![
                TearOperation::Claim {
                    actor: "agent-alpha".into(),
                    lease_seconds: 600,
                },
                TearOperation::Yield {
                    actor: "agent-alpha".into(),
                },
                TearOperation::Claim {
                    actor: "agent-gamma".into(),
                    lease_seconds: 600,
                },
                TearOperation::ConditionalComplete {
                    actor: "agent-alpha".into(),
                    use_stale_revision: true,
                    request_id: "req-s2-stale".into(),
                    payload_tag: "stale-done".into(),
                    delivery: DeliveryMode::NormalAck,
                },
                TearOperation::ConditionalComplete {
                    actor: "agent-gamma".into(),
                    use_stale_revision: false,
                    request_id: "req-s2-real".into(),
                    payload_tag: "real-done".into(),
                    delivery: DeliveryMode::NormalAck,
                },
            ];
            for (i, op) in scripted.into_iter().take(max_steps).enumerate() {
                choices.push(200 + i as u64);
                ops.push(op);
            }
            return (choices, ops);
        }
        _ => {}
    }

    let step_count = 4 + rng.choose(max_steps.saturating_sub(3).max(1));
    let mut issued_requests: Vec<(String, String)> = Vec::new();
    for step in 0..step_count {
        let raw_choice = rng.next_u64();
        choices.push(raw_choice);
        let actor = actors[(raw_choice as usize) % actors.len()].to_string();
        let kind = ((raw_choice >> 8) % 10) as u8;
        let op = match kind {
            0 => TearOperation::Claim {
                actor,
                lease_seconds: 600,
            },
            1 => TearOperation::Renew {
                actor,
                lease_seconds: 600,
            },
            2 => TearOperation::ExpireLease,
            3 => TearOperation::Reclaim {
                actor,
                lease_seconds: 600,
            },
            4 => TearOperation::Yield { actor },
            5 => {
                let req_id = format!("req-s{schedule_idx}-{step}");
                let payload_tag = format!("payload-{}", (raw_choice >> 16) % 3);
                let delivery = match (raw_choice >> 20) % 3 {
                    0 => DeliveryMode::NormalAck,
                    1 => DeliveryMode::LoseAckAfterCommit,
                    _ => DeliveryMode::CrashAfterEffectBeforeReceipt,
                };
                let use_stale_revision = ((raw_choice >> 24) & 1) == 1;
                issued_requests.push((req_id.clone(), payload_tag.clone()));
                TearOperation::ConditionalComplete {
                    actor,
                    use_stale_revision,
                    request_id: req_id,
                    payload_tag,
                    delivery,
                }
            }
            6 => {
                if let Some((req_id, payload_tag)) = issued_requests.last().cloned() {
                    let tamper = (raw_choice >> 24).is_multiple_of(4);
                    TearOperation::RetryRequest {
                        actor,
                        request_id: req_id,
                        payload_tag: if tamper {
                            format!("{payload_tag}-tampered")
                        } else {
                            payload_tag
                        },
                    }
                } else {
                    TearOperation::Claim {
                        actor,
                        lease_seconds: 600,
                    }
                }
            }
            7 => {
                if let Some((req_id, _)) = issued_requests.last().cloned() {
                    TearOperation::ReconcileUnknown {
                        actor,
                        request_id: req_id,
                    }
                } else {
                    TearOperation::DuplicateObservationReadback { actor }
                }
            }
            8 => TearOperation::StaleGenerationAttempt { actor },
            _ => TearOperation::DuplicateObservationReadback { actor },
        };
        ops.push(op);
    }

    (choices, ops)
}

#[derive(Debug, Clone)]
struct ViolationObserved {
    failing_step_index: usize,
    invariant_id: String,
    detail: String,
    before_state: PersistedCustodySnapshot,
    after_state: PersistedCustodySnapshot,
}

struct SequenceExecutionOutcome {
    transitions: Vec<TearTransitionRecord>,
    violation: Option<ViolationObserved>,
}

fn ensure_pilot_dedupe_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS request_dedupe(
            request_id TEXT PRIMARY KEY,
            payload_hash TEXT NOT NULL,
            status TEXT NOT NULL,
            commit_marker TEXT,
            result_envelope TEXT NOT NULL,
            retry_after_ms_hint INTEGER,
            created_at TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("failed to initialize request_dedupe schema: {e}"))
}

fn read_persisted_snapshot(
    conn: &Connection,
    task_id: &str,
) -> Result<PersistedCustodySnapshot, String> {
    let (status, assigned_to, lease_generation, lease_lifecycle, revision): (
        String,
        String,
        i64,
        String,
        i64,
    ) = conn
        .query_row(
            "SELECT status, COALESCE(assigned_to, ''), COALESCE(lease_generation, 0),
                    COALESCE(lease_lifecycle, ''), COALESCE(revision, 0)
             FROM tasks WHERE id = ?1",
            db::params![task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .map_err(|e| format!("snapshot query tasks failed: {e}"))?;

    let mut stmt = conn
        .prepare(
            "SELECT agent_id FROM task_owners
             WHERE task_id = ?1 AND claim_type = 'primary'
             ORDER BY agent_id ASC",
        )
        .map_err(|e| format!("snapshot prepare task_owners failed: {e}"))?;
    let primary_owner_rows: Vec<String> = stmt
        .query_map(db::params![task_id], |r| r.get::<_, String>(0))
        .map_err(|e| format!("snapshot query task_owners failed: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("snapshot collect task_owners failed: {e}"))?;

    let done_event_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_id = ?1 AND event_type = 'task.done'",
            db::params![task_id],
            |r| r.get(0),
        )
        .map_err(|e| format!("snapshot query done events failed: {e}"))?;

    let total_event_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_id = ?1",
            db::params![task_id],
            |r| r.get(0),
        )
        .map_err(|e| format!("snapshot query total events failed: {e}"))?;

    let committed_receipt_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM request_dedupe WHERE status = 'COMMITTED'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("snapshot query committed receipts failed: {e}"))?;

    let unknown_receipt_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM request_dedupe WHERE status = 'UNKNOWN'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("snapshot query unknown receipts failed: {e}"))?;

    Ok(PersistedCustodySnapshot {
        task_id: task_id.to_string(),
        status,
        assigned_to,
        lease_generation: lease_generation.max(0) as u32,
        lease_lifecycle,
        revision,
        primary_owner_rows,
        done_event_count: done_event_count.max(0) as usize,
        committed_receipt_count: committed_receipt_count.max(0) as usize,
        unknown_receipt_count: unknown_receipt_count.max(0) as usize,
        total_event_count: total_event_count.max(0) as usize,
    })
}

const PILOT_TASK_ID: &str = "code_01m9j2382tearpilot";

fn create_initialized_template_store() -> Result<tempfile::TempDir, String> {
    let tmp = tempfile::tempdir().map_err(|e| format!("tempdir creation failed: {e}"))?;
    let store_root = tmp.path().join(".decapod/data");
    std::fs::create_dir_all(&store_root).map_err(|e| format!("store_root creation failed: {e}"))?;
    initialize_todo_db(&store_root).map_err(|e| format!("initialize_todo_db failed: {e}"))?;
    let conn = Connection::open(todo_db_path(&store_root))
        .map_err(|e| format!("open template decapod.db failed: {e}"))?;
    ensure_pilot_dedupe_schema(&conn)?;
    conn.execute(
        "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
         VALUES(?1,'2382tp','Tear Custody Pilot Task','open','1Z','1Z',?2,'root','',0)",
        db::params![PILOT_TASK_ID, "/tear-disposable-workspace"],
    )
    .map_err(|e| format!("seed template task failed: {e}"))?;
    Ok(tmp)
}

fn execute_operation_sequence(
    ops: &[TearOperation],
    fault: TearFaultInjection,
    template_db: Option<&Path>,
) -> Result<SequenceExecutionOutcome, String> {
    let tmp = tempfile::tempdir().map_err(|e| format!("tempdir creation failed: {e}"))?;
    let store_root = tmp.path().join(".decapod/data");
    std::fs::create_dir_all(&store_root).map_err(|e| format!("store_root creation failed: {e}"))?;
    let db_path = todo_db_path(&store_root);
    let task_id = PILOT_TASK_ID;
    let conn = if let Some(template) = template_db {
        std::fs::copy(template, &db_path)
            .map_err(|e| format!("copy template decapod.db failed: {e}"))?;
        Connection::open(&db_path).map_err(|e| format!("open cloned decapod.db failed: {e}"))?
    } else {
        initialize_todo_db(&store_root).map_err(|e| format!("initialize_todo_db failed: {e}"))?;
        let conn =
            Connection::open(&db_path).map_err(|e| format!("open decapod.db failed: {e}"))?;
        ensure_pilot_dedupe_schema(&conn)?;
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
             VALUES(?1,'2382tp','Tear Custody Pilot Task','open','1Z','1Z',?2,'root','',0)",
            db::params![task_id, "/tear-disposable-workspace"],
        )
        .map_err(|e| format!("seed task failed: {e}"))?;
        conn
    };

    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.clone(),
    };

    let mut transitions = Vec::with_capacity(ops.len());
    let mut ever_acknowledged_done = false;
    let mut observed_stale_revisions: std::collections::BTreeMap<String, i64> =
        std::collections::BTreeMap::new();
    let mut expected_unknown_requests: BTreeSet<String> = BTreeSet::new();

    for (step_index, op) in ops.iter().enumerate() {
        let before = read_persisted_snapshot(&conn, task_id)?;
        let (surface, outcome_status) = match op {
            TearOperation::Claim {
                actor,
                lease_seconds,
            } => {
                let resp = claim_task_with_lease(
                    &store_root,
                    task_id,
                    actor,
                    ClaimMode::Exclusive,
                    Some(*lease_seconds),
                    None,
                )
                .map_err(|e| format!("claim_task_with_lease failed: {e}"))?;
                let mut status_str = resp["status"].as_str().unwrap_or("error").to_string();

                // Disposable test-only negative control fault hook:
                // simulates an unfenced dual-owner race inserting a second primary owner.
                if fault == TearFaultInjection::AllowDuplicateCustodyOwner
                    && status_str == "conflict"
                    && !before.assigned_to.is_empty()
                    && before.assigned_to != *actor
                {
                    let _ = conn.execute(
                        "INSERT OR IGNORE INTO task_owners(id, task_id, agent_id, claimed_at, claim_type)
                         VALUES(?1, ?2, ?3, '2Z', 'primary')",
                        db::params![format!("fault_owner_{step_index}"), task_id, actor],
                    );
                    status_str = "fault_injected_duplicate_owner".to_string();
                }

                if status_str == "ok" {
                    let after_claim = read_persisted_snapshot(&conn, task_id)?;
                    observed_stale_revisions.insert(actor.clone(), after_claim.revision);
                }
                (ExercisedSurface::RealSqliteTodoApi, status_str)
            }
            TearOperation::Renew {
                actor,
                lease_seconds,
            } => {
                let resp = renew_claim_lease(&store_root, task_id, actor, Some(*lease_seconds))
                    .map_err(|e| format!("renew_claim_lease failed: {e}"))?;
                let status_str = resp["status"].as_str().unwrap_or("error").to_string();
                if status_str == "ok" {
                    let after_renew = read_persisted_snapshot(&conn, task_id)?;
                    observed_stale_revisions.insert(actor.clone(), after_renew.revision);
                }
                (ExercisedSurface::RealSqliteTodoApi, status_str)
            }
            TearOperation::ExpireLease => {
                if !before.assigned_to.is_empty() && before.status == "open" {
                    conn.execute(
                        "UPDATE agents SET last_seen = '1Z' WHERE agent_id = ?1",
                        db::params![before.assigned_to],
                    )
                    .map_err(|e| format!("expire lease agent presence trigger failed: {e}"))?;
                    (
                        ExercisedSurface::ControlledStandIn,
                        "lease_expired_standin".to_string(),
                    )
                } else {
                    (
                        ExercisedSurface::ControlledStandIn,
                        "noop_no_active_lease".to_string(),
                    )
                }
            }
            TearOperation::Reclaim {
                actor,
                lease_seconds,
            } => {
                let resp = claim_task_with_lease(
                    &store_root,
                    task_id,
                    actor,
                    ClaimMode::Exclusive,
                    Some(*lease_seconds),
                    None,
                )
                .map_err(|e| format!("reclaim claim_task_with_lease failed: {e}"))?;
                let status_str = resp["status"].as_str().unwrap_or("error").to_string();
                if status_str == "ok" {
                    let after_reclaim = read_persisted_snapshot(&conn, task_id)?;
                    observed_stale_revisions.insert(actor.clone(), after_reclaim.revision);
                }
                (ExercisedSurface::RealSqliteTodoApi, status_str)
            }
            TearOperation::Yield { actor } => {
                let resp = yield_claim_lease(&store_root, task_id, actor, "pilot yield")
                    .map_err(|e| format!("yield_claim_lease failed: {e}"))?;
                let status_str = resp["status"].as_str().unwrap_or("error").to_string();
                (ExercisedSurface::RealSqliteTodoApi, status_str)
            }
            TearOperation::ConditionalComplete {
                actor,
                use_stale_revision,
                request_id,
                payload_tag,
                delivery,
            } => {
                let payload_hash = sha256_hex(format!("{actor}:{payload_tag}").as_bytes());
                let expected_rev = if *use_stale_revision {
                    observed_stale_revisions
                        .get(actor)
                        .copied()
                        .unwrap_or_else(|| before.revision.saturating_sub(1))
                } else {
                    before.revision
                };

                // Check existing dedupe entry first (matching group_broker.rs contract).
                let existing: Option<(String, String)> = conn
                    .query_row(
                        "SELECT payload_hash, status FROM request_dedupe WHERE request_id = ?1",
                        db::params![request_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| format!("dedupe lookup failed: {e}"))?;

                let status_str = if let Some((existing_hash, existing_status)) = existing {
                    if existing_hash != payload_hash {
                        "BROKER_DEDUPE_PAYLOAD_MISMATCH".to_string()
                    } else {
                        format!("dedupe_replay:{existing_status}")
                    }
                } else {
                    // Persist UNKNOWN before execution (exact #1935/#2174 protocol).
                    conn.execute(
                        "INSERT INTO request_dedupe(request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES(?1, ?2, 'UNKNOWN', NULL, ?3, 5000, '2Z')",
                        db::params![
                            request_id,
                            payload_hash,
                            serde_json::json!({"error": "BROKER_EXECUTION_STARTED_OUTCOME_UNKNOWN", "request_id": request_id}).to_string()
                        ],
                    )
                    .map_err(|e| format!("dedupe pre-exec UNKNOWN insert failed: {e}"))?;

                    let is_authorized_owner =
                        !before.assigned_to.is_empty() && before.assigned_to == *actor;
                    let mutation_resp = if !is_authorized_owner {
                        serde_json::json!({"status": "conflict", "reason": "not_current_custody_owner"})
                    } else if *use_stale_revision {
                        update_status(
                            &store,
                            task_id,
                            expected_rev,
                            "open",
                            "done",
                            "task.done",
                            serde_json::json!({"actor": actor, "request_id": request_id}),
                        )
                        .map_err(|e| format!("stale update_status failed: {e}"))?
                    } else {
                        // Retire exclusive lease custody via real yield_claim_lease before
                        // conditional status transition to done (matching #2174 CompleteAndRetireCustody).
                        let yield_resp = yield_claim_lease(
                            &store_root,
                            task_id,
                            actor,
                            "retire custody for conditional completion",
                        )
                        .map_err(|e| format!("yield before conditional complete failed: {e}"))?;
                        if yield_resp["status"] == "ok" {
                            let post_yield_rev = get_task(&store_root, task_id)
                                .map_err(|e| format!("get_task after yield failed: {e}"))?
                                .map(|t| t.revision)
                                .unwrap_or(expected_rev);
                            update_status(
                                &store,
                                task_id,
                                post_yield_rev,
                                "open",
                                "done",
                                "task.done",
                                serde_json::json!({"actor": actor, "request_id": request_id}),
                            )
                            .map_err(|e| format!("update_status failed: {e}"))?
                        } else {
                            yield_resp
                        }
                    };

                    let committed = mutation_resp["status"] == "ok";
                    match delivery {
                        DeliveryMode::NormalAck => {
                            let final_dedupe = if committed {
                                ever_acknowledged_done = true;
                                "COMMITTED"
                            } else {
                                "NOT_COMMITTED"
                            };
                            conn.execute(
                                "UPDATE request_dedupe SET status = ?1, commit_marker = ?2, result_envelope = ?3, retry_after_ms_hint = NULL WHERE request_id = ?4",
                                db::params![
                                    final_dedupe,
                                    committed.then(|| format!("commit:{request_id}")),
                                    mutation_resp.to_string(),
                                    request_id
                                ],
                            )
                            .map_err(|e| format!("dedupe finalize failed: {e}"))?;
                            format!("normal:{final_dedupe}")
                        }
                        DeliveryMode::LoseAckAfterCommit => {
                            let final_dedupe = if committed {
                                "COMMITTED"
                            } else {
                                "NOT_COMMITTED"
                            };
                            conn.execute(
                                "UPDATE request_dedupe SET status = ?1, commit_marker = ?2, result_envelope = ?3, retry_after_ms_hint = NULL WHERE request_id = ?4",
                                db::params![
                                    final_dedupe,
                                    committed.then(|| format!("commit:{request_id}")),
                                    mutation_resp.to_string(),
                                    request_id
                                ],
                            )
                            .map_err(|e| format!("dedupe finalize lose-ack failed: {e}"))?;
                            format!("lose_ack:{final_dedupe}")
                        }
                        DeliveryMode::CrashAfterEffectBeforeReceipt => {
                            // Leave request_dedupe in truthful UNKNOWN state after effect!
                            expected_unknown_requests.insert(request_id.clone());
                            if fault == TearFaultInjection::DropUnknownReceiptOnCrash && committed {
                                // Disposable negative control fault: drops UNKNOWN receipt on crash.
                                let _ = conn.execute(
                                    "DELETE FROM request_dedupe WHERE request_id = ?1",
                                    db::params![request_id],
                                );
                            }
                            if committed {
                                "crash_after_effect_unknown".to_string()
                            } else {
                                "crash_before_effect_unknown".to_string()
                            }
                        }
                    }
                };
                (ExercisedSurface::RealSqliteReceiptStore, status_str)
            }
            TearOperation::RetryRequest {
                actor,
                request_id,
                payload_tag,
            } => {
                let payload_hash = sha256_hex(format!("{actor}:{payload_tag}").as_bytes());
                let existing: Option<(String, String)> = conn
                    .query_row(
                        "SELECT payload_hash, status FROM request_dedupe WHERE request_id = ?1",
                        db::params![request_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| format!("retry dedupe lookup failed: {e}"))?;
                let status_str = match existing {
                    Some((existing_hash, existing_status)) => {
                        if existing_hash != payload_hash {
                            "BROKER_DEDUPE_PAYLOAD_MISMATCH".to_string()
                        } else if existing_status == "COMMITTED" {
                            ever_acknowledged_done = true;
                            "retry_idempotent_committed".to_string()
                        } else if existing_status == "UNKNOWN" {
                            "retry_truthful_unknown".to_string()
                        } else {
                            "retry_not_committed".to_string()
                        }
                    }
                    None => {
                        if fault == TearFaultInjection::DropUnknownReceiptOnCrash
                            && expected_unknown_requests.contains(request_id)
                        {
                            // Because the UNKNOWN receipt was dropped by the fault, a blind retry
                            // re-executes a duplicate task.done event into SQLite!
                            let next_seq: i64 = conn
                                .query_row(
                                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE stream = 'todo'",
                                    [],
                                    |r| r.get(0),
                                )
                                .unwrap_or(999);
                            let _ = conn.execute(
                                "INSERT INTO events(event_id, ts, seq, stream, subject_kind, subject_id, event_type, payload, actor)
                                 VALUES(?1, '3Z', ?2, 'todo', 'task', ?3, 'task.done', ?4, ?5)",
                                db::params![
                                    format!("dup_ev_{step_index}"),
                                    next_seq,
                                    task_id,
                                    serde_json::json!({"request_id": request_id, "duplicate_retry": true}).to_string(),
                                    actor
                                ],
                            );
                            "fault_duplicate_retry_executed".to_string()
                        } else {
                            "retry_unknown_request_id".to_string()
                        }
                    }
                };
                (ExercisedSurface::RealSqliteReceiptStore, status_str)
            }
            TearOperation::ReconcileUnknown {
                actor: _,
                request_id,
            } => {
                let existing: Option<String> = conn
                    .query_row(
                        "SELECT status FROM request_dedupe WHERE request_id = ?1",
                        db::params![request_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| format!("reconcile dedupe lookup failed: {e}"))?;
                let status_str = if existing.as_deref() == Some("UNKNOWN") {
                    let task_now = get_task(&store_root, task_id)
                        .map_err(|e| format!("reconcile get_task failed: {e}"))?;
                    let matching_event: i64 = conn
                        .query_row(
                            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_id = ?1 AND event_type = 'task.done' AND payload LIKE ?2",
                            db::params![task_id, format!("%{request_id}%")],
                            |r| r.get(0),
                        )
                        .map_err(|e| format!("reconcile events lookup failed: {e}"))?;
                    let settled = if task_now.as_ref().is_some_and(|t| t.status == "done")
                        && matching_event > 0
                    {
                        ever_acknowledged_done = true;
                        "COMMITTED"
                    } else {
                        "NOT_COMMITTED"
                    };
                    conn.execute(
                        "UPDATE request_dedupe SET status = ?1, commit_marker = ?2, retry_after_ms_hint = NULL WHERE request_id = ?3",
                        db::params![
                            settled,
                            (settled == "COMMITTED").then(|| format!("reconciled:{request_id}")),
                            request_id
                        ],
                    )
                    .map_err(|e| format!("reconcile dedupe update failed: {e}"))?;
                    expected_unknown_requests.remove(request_id);
                    format!("reconciled:{settled}")
                } else {
                    "reconcile_noop".to_string()
                };
                (ExercisedSurface::RealSqliteReceiptStore, status_str)
            }
            TearOperation::StaleGenerationAttempt { actor } => {
                let is_stale_actor = !before.assigned_to.is_empty() && before.assigned_to != *actor;
                if is_stale_actor {
                    let stale_rev = observed_stale_revisions
                        .get(actor)
                        .copied()
                        .unwrap_or_else(|| before.revision.saturating_sub(1).max(0));
                    let renew_resp = renew_claim_lease(&store_root, task_id, actor, Some(600))
                        .map_err(|e| format!("stale renew_claim_lease failed: {e}"))?;
                    let done_resp = update_status(
                        &store,
                        task_id,
                        stale_rev,
                        "open",
                        "done",
                        "task.done",
                        serde_json::json!({"actor": actor, "stale_attempt": true}),
                    )
                    .map_err(|e| format!("stale update_status failed: {e}"))?;

                    let mut status_str = format!(
                        "stale_fenced:renew={},done={}",
                        renew_resp["status"].as_str().unwrap_or("?"),
                        done_resp["status"].as_str().unwrap_or("?")
                    );

                    // Disposable test-only negative control fault hook:
                    // simulates a buggy stale-generation mutation bypassing the fence.
                    if fault == TearFaultInjection::BypassStaleGenerationFence
                        && before.status == "open"
                    {
                        let _ = conn.execute(
                            "UPDATE tasks SET status = 'done', revision = revision + 1 WHERE id = ?1",
                            db::params![task_id],
                        );
                        status_str = "fault_injected_stale_mutation".to_string();
                    }
                    (ExercisedSurface::RealSqliteTodoApi, status_str)
                } else {
                    (
                        ExercisedSurface::RealSqliteTodoApi,
                        "stale_attempt_skipped_current_or_unassigned".to_string(),
                    )
                }
            }
            TearOperation::DuplicateObservationReadback { actor: _ } => {
                let task_read = get_task(&store_root, task_id)
                    .map_err(|e| format!("get_task readback failed: {e}"))?;
                let status_str = match task_read {
                    Some(t) => format!("readback:status={},rev={}", t.status, t.revision),
                    None => "readback:missing".to_string(),
                };
                (ExercisedSurface::RealSqliteTodoApi, status_str)
            }
        };

        let after = read_persisted_snapshot(&conn, task_id)?;
        let violation = check_all_invariants(
            step_index,
            op,
            &outcome_status,
            &before,
            &after,
            ever_acknowledged_done,
            &expected_unknown_requests,
            &conn,
        )?;

        transitions.push(TearTransitionRecord {
            step_index,
            operation: op.clone(),
            exercised_surface: surface,
            outcome_status,
            before: before.clone(),
            after: after.clone(),
        });

        if let Some(v) = violation {
            return Ok(SequenceExecutionOutcome {
                transitions,
                violation: Some(v),
            });
        }
    }

    Ok(SequenceExecutionOutcome {
        transitions,
        violation: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn check_all_invariants(
    step_index: usize,
    op: &TearOperation,
    outcome_status: &str,
    before: &PersistedCustodySnapshot,
    after: &PersistedCustodySnapshot,
    ever_acknowledged_done: bool,
    expected_unknown_requests: &BTreeSet<String>,
    conn: &Connection,
) -> Result<Option<ViolationObserved>, String> {
    // 1. INV-SINGLE-CUSTODY-OWNER
    if after.primary_owner_rows.len() > 1 {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_SINGLE_CUSTODY_OWNER.to_string(),
            detail: format!(
                "multiple active primary owners in task_owners: {:?}",
                after.primary_owner_rows
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }
    if !after.assigned_to.is_empty()
        && !after.primary_owner_rows.is_empty()
        && after.primary_owner_rows[0] != after.assigned_to
    {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_SINGLE_CUSTODY_OWNER.to_string(),
            detail: format!(
                "tasks.assigned_to='{}' diverges from task_owners primary '{}'",
                after.assigned_to, after.primary_owner_rows[0]
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }

    // 2. INV-NO-ACK-LOSS-OR-DUPLICATE
    if ever_acknowledged_done && after.status != "done" {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_NO_ACK_LOSS_OR_DUPLICATE.to_string(),
            detail: format!(
                "acknowledged done completion was lost: persisted status is '{}'",
                after.status
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }
    if after.done_event_count > 1 {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_NO_ACK_LOSS_OR_DUPLICATE.to_string(),
            detail: format!(
                "duplicate completion effect persisted: done_event_count={}",
                after.done_event_count
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }

    // 3. INV-NO-STALE-GEN-MUTATION
    if after.lease_generation < before.lease_generation || after.revision < before.revision {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_NO_STALE_GEN_MUTATION.to_string(),
            detail: format!(
                "monotonic counter regressed: lease_generation {}->{}, revision {}->{}",
                before.lease_generation, after.lease_generation, before.revision, after.revision
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }
    if let TearOperation::StaleGenerationAttempt { actor } = op {
        let was_stale = !before.assigned_to.is_empty() && before.assigned_to != *actor;
        if was_stale
            && (after.assigned_to != before.assigned_to
                || after.status != before.status
                || after.lease_generation != before.lease_generation
                || after.revision != before.revision)
        {
            return Ok(Some(ViolationObserved {
                failing_step_index: step_index,
                invariant_id: INV_NO_STALE_GEN_MUTATION.to_string(),
                detail: format!(
                    "stale actor '{actor}' mutated custody while owner was '{}' (status {}->{}, assigned_to {}->{})",
                    before.assigned_to,
                    before.status,
                    after.status,
                    before.assigned_to,
                    after.assigned_to
                ),
                before_state: before.clone(),
                after_state: after.clone(),
            }));
        }
    }
    if matches!(op, TearOperation::DuplicateObservationReadback { .. })
        && (after.assigned_to != before.assigned_to
            || after.status != before.status
            || after.revision != before.revision)
    {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_NO_STALE_GEN_MUTATION.to_string(),
            detail: "read-only observation mutated persisted task state".to_string(),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }

    // 4. INV-TRUTHFUL-UNKNOWN-OUTCOME
    for req_id in expected_unknown_requests {
        let row_status: Option<String> = conn
            .query_row(
                "SELECT status FROM request_dedupe WHERE request_id = ?1",
                db::params![req_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| format!("check unknown receipt failed: {e}"))?;
        if row_status.as_deref() != Some("UNKNOWN") {
            return Ok(Some(ViolationObserved {
                failing_step_index: step_index,
                invariant_id: INV_TRUTHFUL_UNKNOWN_OUTCOME.to_string(),
                detail: format!(
                    "interrupted request '{req_id}' lost truthful UNKNOWN receipt (observed={row_status:?})"
                ),
                before_state: before.clone(),
                after_state: after.clone(),
            }));
        }
    }

    // 5. INV-SAFE-RECOVERY
    if let TearOperation::ReconcileUnknown { request_id, .. } = op
        && outcome_status == "reconciled:COMMITTED"
        && after.status != "done"
    {
        return Ok(Some(ViolationObserved {
            failing_step_index: step_index,
            invariant_id: INV_SAFE_RECOVERY.to_string(),
            detail: format!(
                "reconciliation marked '{request_id}' COMMITTED while persisted task status is '{}'",
                after.status
            ),
            before_state: before.clone(),
            after_state: after.clone(),
        }));
    }

    Ok(None)
}

/// Deterministic delta-debugging counterexample minimizer:
/// shrinks a failing operation sequence to a minimal failing subsequence while
/// preserving the exact violated invariant ID.
fn minimize_failing_sequence(
    failing_ops: &[TearOperation],
    fault: TearFaultInjection,
    target_invariant_id: &str,
    max_trials: usize,
    template_db: Option<&Path>,
) -> (Vec<TearOperation>, usize, Option<ViolationObserved>) {
    let mut best = failing_ops.to_vec();
    let mut best_violation: Option<ViolationObserved> = None;
    let mut trials = 0usize;

    // 1. Greedy single-element removal passes from earliest to latest until fixed point.
    let mut improved = true;
    while improved && best.len() > 1 && trials < max_trials {
        improved = false;
        let mut idx = 0usize;
        while idx < best.len() && trials < max_trials {
            let mut candidate = best.clone();
            candidate.remove(idx);
            trials += 1;
            if let Ok(outcome) = execute_operation_sequence(&candidate, fault, template_db)
                && let Some(v) = outcome.violation
                && v.invariant_id == target_invariant_id
            {
                best = candidate[..=v.failing_step_index].to_vec();
                best_violation = Some(v);
                improved = true;
                break;
            }
            idx += 1;
        }
    }

    // Re-evaluate final minimal sequence if we never updated `best_violation`.
    if best_violation.is_none()
        && let Ok(outcome) = execute_operation_sequence(&best, fault, template_db)
    {
        best_violation = outcome.violation;
    }

    (best, trials, best_violation)
}

fn build_non_pass_result(
    config: &TearExplorationConfig,
    disposition: TearAssuranceDisposition,
    coverage: TearCoverageMetrics,
    rejection_reasons: Vec<String>,
) -> TearExplorationResult {
    TearExplorationResult {
        schema: TEAR_PILOT_SCHEMA.to_string(),
        disposition,
        is_exhaustive_proof: false,
        grants_validation_readiness: false,
        scope: config.scope.clone(),
        candidate_sha: config.candidate_sha.clone(),
        model_digest: config.model_digest.clone(),
        provider_name: "anomalyco/tear".to_string(),
        provider_pinned_commit: TEAR_PINNED_COMMIT.to_string(),
        provider_version: TEAR_PINNED_CLI_VERSION.to_string(),
        seed: config.seed,
        scheduler: config.scheduler.clone(),
        run_bounds: config.bounds.clone(),
        boundary: config.boundary.clone(),
        coverage,
        counterexample: None,
        rejection_reasons,
        evidence_refs: Vec::new(),
    }
}

fn find_binary_on_path(bin_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(input: &str) -> Result<Vec<u8>, String> {
    if !input.len().is_multiple_of(2) {
        return Err("invalid hex length in replay token".to_string());
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = hex_nibble(bytes[i])?;
        let lo = hex_nibble(bytes[i + 1])?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex character in replay token: {b}")),
    }
}

// ============================================================================
// Composed-Contract Seam Exploration & Exact Replay (#2382 follow-up,
// coordinated with #2400 and #2147).
//
// Exercises two independently specified Decapod Local components together:
//   - Component A (Custody Lease & Generation Authority: real SQLite `tasks` +
//     `task_owners` via `claim_task_with_lease` and lease expiry/reclaim).
//   - Component B (Mutation Dedupe & Receipt Store: real SQLite `request_dedupe`
//     enforcing request_id/payload_hash binding and COMMITTED/UNKNOWN receipts).
//
// Composed Seam Obligation (`INV-SEAM-RECEIPT-GENERATION-BOUND`):
//   A cached COMMITTED receipt in Component B that was issued under actor X at
//   lease generation g1 MUST NOT authorize a state-advancing or custody-scoped
//   effect across a generation takeover to actor Y at generation g2 > g1.
//   Both Component A and Component B can pass every standalone component check
//   while a defective seam implementation (`BuggyUnfencedReceiptReplay`) fails
//   the composed seam obligation.
// ============================================================================

pub const TEAR_COMPOSED_SEAM_SCHEMA: &str = "decapod.tear-composed-seam.v1";
pub const TEAR_SEAM_TOKEN_PREFIX: &str = "tpbt1_decapod_seam_";
pub const INV_SEAM_RECEIPT_GENERATION_BOUND: &str = "INV-SEAM-RECEIPT-GENERATION-BOUND";
pub const INV_COMPONENT_A_SINGLE_OWNER_MONOTONIC_GEN: &str =
    "INV-COMPONENT-A-SINGLE-OWNER-MONOTONIC-GEN";
pub const INV_COMPONENT_B_RECEIPT_PAYLOAD_INTEGRITY: &str =
    "INV-COMPONENT-B-RECEIPT-PAYLOAD-INTEGRITY";

/// Explicit epistemic distinction between verification methods (#2400 / #2382).
/// Prevents conflating bounded exploration or sampled checks with exhaustive
/// finite-model coverage or deductive theorem proof.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TearAssuranceMethodKind {
    /// Complete state-space enumeration over an explicit finite abstraction.
    ExhaustiveFiniteModel,
    /// Seeded, bounded schedule exploration against real/controlled implementation surfaces.
    BoundedExploration,
    /// Pointwise or randomized checks over selected inputs/scenarios.
    SampledCheck,
    /// Machine-checked deductive proof over a formalized semantics.
    TheoremProof,
}

/// Non-conflated method taxonomy recorded alongside composed seam evidence.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TearAssuranceMethodTaxonomy {
    pub active_method: TearAssuranceMethodKind,
    pub exhaustive_finite_model_definition: String,
    pub bounded_exploration_definition: String,
    pub sampled_check_definition: String,
    pub theorem_proof_definition: String,
    /// Always `false`: bounded exploration never asserts universal production correctness.
    pub asserts_universal_production_correctness: bool,
    /// Always `false`: separate verification lane never grants validation readiness.
    pub grants_validation_readiness: bool,
}

impl TearAssuranceMethodTaxonomy {
    pub fn bounded_exploration_default() -> Self {
        Self {
            active_method: TearAssuranceMethodKind::BoundedExploration,
            exhaustive_finite_model_definition:
                "Complete enumeration of all reachable states within a declared finite state abstraction; proves properties only for that finite model."
                    .to_string(),
            bounded_exploration_definition:
                "Deterministic seeded exploration over bounded schedules and step counts against real Local SQLite components; finds concrete counterexamples or reports 0 observed counterexamples within declared bounds."
                    .to_string(),
            sampled_check_definition:
                "Targeted unit, fixture, or property examples covering specific scenarios without exhaustive state-space coverage."
                    .to_string(),
            theorem_proof_definition:
                "Machine-checked deductive proof over formal axioms and semantics; not claimed by this Rust exploration lane."
                    .to_string(),
            asserts_universal_production_correctness: false,
            grants_validation_readiness: false,
        }
    }
}

/// Selects the real fenced seam implementation or the deliberately defective
/// synthetic fixture used to prove the composed seam checker detects material violations.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TearSeamImplementation {
    /// Real Decapod seam: binds every replayed COMMITTED receipt to the current
    /// active SQLite custody owner and lease generation before authorizing effect.
    #[default]
    FencedDecapodSeam,
    /// Deliberately incorrect synthetic seam fixture: Component A (SQLite custody)
    /// and Component B (SQLite request_dedupe) each pass all standalone component
    /// invariants, but the seam trusts a matching COMMITTED receipt without
    /// re-checking current SQLite custody owner and lease generation.
    BuggyUnfencedReceiptReplay,
}

/// Explicit specification record for the composed custody + dedupe seam contract.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ComposedContractSpecification {
    pub contract_id: String,
    pub state_domain: Vec<String>,
    pub transition_domain: Vec<String>,
    pub preconditions: Vec<String>,
    pub postconditions: Vec<String>,
    pub component_a_invariants: Vec<String>,
    pub component_b_invariants: Vec<String>,
    pub seam_invariants: Vec<String>,
    pub liveness_fairness_assumptions: Vec<String>,
    pub exact_bounds: TearRunBounds,
    pub exercised_implementation_scope: Vec<String>,
    pub refusal_semantics: Vec<String>,
    pub assurance_taxonomy: TearAssuranceMethodTaxonomy,
}

impl ComposedContractSpecification {
    pub fn custody_receipt_seam(bounds: TearRunBounds) -> Self {
        Self {
            contract_id: "decapod.composed-contract.custody-receipt-seam.v1".to_string(),
            state_domain: vec![
                "Component A (SQLite tasks + task_owners): (status, assigned_to, lease_generation >= 0, lease_lifecycle, primary_owner_rows)".to_string(),
                "Component B (SQLite request_dedupe): map request_id -> (payload_hash, status in {UNKNOWN, COMMITTED}, issued_actor, issued_generation)".to_string(),
                "Seam authorization log: sequence of (step_index, actor, request_id, authorized_effect, refusal_code)".to_string(),
            ],
            transition_domain: vec![
                "claim(actor, lease_seconds)".to_string(),
                "record_receipt(actor, request_id, payload_tag)".to_string(),
                "expire_lease() [controlled timestamp stand-in on disposable store]".to_string(),
                "reclaim(actor, lease_seconds)".to_string(),
                "authorize_via_receipt(actor, request_id, payload_tag)".to_string(),
                "mismatch_payload_probe(actor, request_id, wrong_payload_tag)".to_string(),
            ],
            preconditions: vec![
                "Disposable SQLite store initialized via real initialize_todo_db with one open pilot task and request_dedupe table.".to_string(),
                "record_receipt requires actor to hold the active primary custody lease at recording time.".to_string(),
                "reclaim requires prior exclusive lease expiry before a different actor acquires a successor generation.".to_string(),
            ],
            postconditions: vec![
                "Component A postcondition: at most one primary owner row exists in task_owners, matching tasks.assigned_to, and lease_generation never decreases.".to_string(),
                "Component B postcondition: identical (request_id, payload_hash) returns the persisted COMMITTED receipt; mismatched payload_hash is refused with BROKER_DEDUPE_PAYLOAD_MISMATCH.".to_string(),
                "Composed seam postcondition: authorize_via_receipt returns authorized ONLY when live SQLite assigned_to == receipt.issued_actor AND live SQLite lease_generation == receipt.issued_generation; otherwise it refuses with SEAM_STALE_CUSTODY_GENERATION_REFUSED.".to_string(),
            ],
            component_a_invariants: vec![
                format!("{INV_COMPONENT_A_SINGLE_OWNER_MONOTONIC_GEN}: <= 1 primary owner row, tasks.assigned_to agrees with task_owners, lease_generation is monotonic non-decreasing."),
            ],
            component_b_invariants: vec![
                format!("{INV_COMPONENT_B_RECEIPT_PAYLOAD_INTEGRITY}: request_dedupe preserves exact (request_id, payload_hash) receipt bindings and rejects payload mismatch without mutating stored receipts."),
            ],
            seam_invariants: vec![
                format!("{INV_SEAM_RECEIPT_GENERATION_BOUND}: no cached Component B receipt from (actor X, generation g1) may authorize a custody-scoped effect once Component A has advanced to owner Y != X or generation g2 > g1."),
            ],
            liveness_fairness_assumptions: vec![
                "Bounded weak fairness for lease reclaim: once ExpireLease marks the active holder stale in the disposable store, a subsequent Reclaim step is deterministically enabled within the schedule step bound.".to_string(),
                "No unbounded network, wall-clock, OS scheduler, or crash-recovery liveness assumption is claimed beyond the finite bounded schedules executed in isolated TempDir SQLite stores.".to_string(),
            ],
            exact_bounds: bounds,
            exercised_implementation_scope: vec![
                "Real Decapod Local SQLite custody APIs: initialize_todo_db, claim_task_with_lease, read_persisted_snapshot over tasks and task_owners.".to_string(),
                "Real SQLite request_dedupe table reads/writes on the same disposable TempDir database.".to_string(),
                "Controlled stand-in: ExpireLease sets agents.last_seen = '1Z' to model deterministic lease expiry without sleeping wall-clock time.".to_string(),
                "Out of scope: hosted Cloud/Propodus transport, multi-host clock skew, filesystem crash tearing, and CI/PR validation gates.".to_string(),
            ],
            refusal_semantics: vec![
                "SEAM_STALE_CUSTODY_GENERATION_REFUSED: seam rejects receipt replay when active SQLite owner or lease_generation differs from the receipt's issuing custody fence.".to_string(),
                "BROKER_DEDUPE_PAYLOAD_MISMATCH: Component B rejects same request_id with a different payload_hash.".to_string(),
                "SEAM_UNKNOWN_RECEIPT_REFUSED: seam rejects authorization when no COMMITTED receipt exists for request_id.".to_string(),
                "TEAR_SEAM_ZERO_BOUNDS / TEAR_SEAM_UNCONTROLLED_BOUNDARY / TEAR_SEAM_TOKEN_INVALID: exploration and replay fail closed on invalid bounds, leaky determinism boundaries, or tampered tokens.".to_string(),
            ],
            assurance_taxonomy: TearAssuranceMethodTaxonomy::bounded_exploration_default(),
        }
    }
}

/// Configuration for composed custody + dedupe seam exploration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComposedSeamConfig {
    pub candidate_sha: String,
    pub model_digest: String,
    pub seed: u64,
    pub scheduler: String,
    pub bounds: TearRunBounds,
    pub boundary: TearDeterminismBoundary,
    pub implementation: TearSeamImplementation,
}

impl ComposedSeamConfig {
    pub fn canonical(
        candidate_sha: impl Into<String>,
        seed: u64,
        implementation: TearSeamImplementation,
    ) -> Self {
        Self {
            candidate_sha: candidate_sha.into(),
            model_digest: compute_composed_seam_model_digest(),
            seed,
            scheduler: "seeded-splitmix64-composed-seam-v1".to_string(),
            bounds: TearRunBounds {
                max_schedules: 24,
                max_steps_per_schedule: 12,
                max_shrink_trials: 64,
                time_budget_ms: 60_000,
            },
            boundary: TearDeterminismBoundary::decapod_local_custody_pilot(),
            implementation,
        }
    }
}

pub fn compute_composed_seam_model_digest() -> String {
    let descriptor = format!(
        "{TEAR_COMPOSED_SEAM_SCHEMA}|{}|{}|{}|{}",
        TEAR_PINNED_COMMIT,
        INV_COMPONENT_A_SINGLE_OWNER_MONOTONIC_GEN,
        INV_COMPONENT_B_RECEIPT_PAYLOAD_INTEGRITY,
        INV_SEAM_RECEIPT_GENERATION_BOUND
    );
    format!("sha256:{}", sha256_hex(descriptor.as_bytes()))
}

/// Operations executed across Component A (custody) and Component B (dedupe receipts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SeamOperation {
    Claim {
        actor: String,
        lease_seconds: u64,
    },
    RecordReceipt {
        actor: String,
        request_id: String,
        payload_tag: String,
    },
    ExpireLease,
    Reclaim {
        actor: String,
        lease_seconds: u64,
    },
    AuthorizeViaReceipt {
        actor: String,
        request_id: String,
        payload_tag: String,
    },
    MismatchPayloadProbe {
        actor: String,
        request_id: String,
        wrong_payload_tag: String,
    },
}

/// SHA-256-checked exact replay token for composed-contract seam counterexamples.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SeamReplayToken {
    pub token: String,
    pub schema_version: String,
    pub seed: u64,
    pub scheduler: String,
    pub model_digest: String,
    pub candidate_sha: String,
    pub bounds: TearRunBounds,
    pub implementation: TearSeamImplementation,
    pub minimized_operations: Vec<SeamOperation>,
    pub digest_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SeamReplayTokenPayload {
    schema_version: String,
    seed: u64,
    scheduler: String,
    model_digest: String,
    candidate_sha: String,
    bounds: TearRunBounds,
    implementation: TearSeamImplementation,
    minimized_operations: Vec<SeamOperation>,
}

impl SeamReplayToken {
    pub fn build(
        config: &ComposedSeamConfig,
        minimized_operations: Vec<SeamOperation>,
    ) -> Result<Self, String> {
        let payload = SeamReplayTokenPayload {
            schema_version: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
            seed: config.seed,
            scheduler: config.scheduler.clone(),
            model_digest: config.model_digest.clone(),
            candidate_sha: config.candidate_sha.clone(),
            bounds: config.bounds.clone(),
            implementation: config.implementation,
            minimized_operations: minimized_operations.clone(),
        };
        let encoded = serde_json::to_vec(&payload)
            .map_err(|e| format!("seam replay token encode error: {e}"))?;
        let digest_sha256 = sha256_hex(&encoded);
        let token = format!(
            "{TEAR_SEAM_TOKEN_PREFIX}{}.{}",
            hex_encode(&encoded),
            &digest_sha256[..16]
        );
        Ok(Self {
            token,
            schema_version: payload.schema_version,
            seed: payload.seed,
            scheduler: payload.scheduler,
            model_digest: payload.model_digest,
            candidate_sha: payload.candidate_sha,
            bounds: payload.bounds,
            implementation: payload.implementation,
            minimized_operations,
            digest_sha256,
        })
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(TEAR_SEAM_TOKEN_PREFIX)
            .ok_or_else(|| {
                format!("TEAR_SEAM_TOKEN_INVALID: expected prefix '{TEAR_SEAM_TOKEN_PREFIX}'")
            })?;
        let (hex_payload, short_digest) = body.rsplit_once('.').ok_or_else(|| {
            "TEAR_SEAM_TOKEN_INVALID: missing integrity digest separator".to_string()
        })?;
        let bytes = hex_decode(hex_payload)?;
        let digest_sha256 = sha256_hex(&bytes);
        if &digest_sha256[..16] != short_digest {
            return Err(format!(
                "TEAR_SEAM_TOKEN_INVALID: digest mismatch expected {}, got {}",
                &digest_sha256[..16],
                short_digest
            ));
        }
        let payload: SeamReplayTokenPayload = serde_json::from_slice(&bytes)
            .map_err(|e| format!("TEAR_SEAM_TOKEN_INVALID: json decode error: {e}"))?;
        if payload.schema_version != TEAR_COMPOSED_SEAM_SCHEMA {
            return Err(format!(
                "TEAR_SEAM_TOKEN_INVALID: unsupported schema {}",
                payload.schema_version
            ));
        }
        Ok(Self {
            token: trimmed.to_string(),
            schema_version: payload.schema_version,
            seed: payload.seed,
            scheduler: payload.scheduler,
            model_digest: payload.model_digest,
            candidate_sha: payload.candidate_sha,
            bounds: payload.bounds,
            implementation: payload.implementation,
            minimized_operations: payload.minimized_operations,
            digest_sha256,
        })
    }
}

/// Preserved minimal counterexample proving Component A and Component B passed
/// standalone checks while the composed seam obligation failed.
#[derive(Debug, Clone, Serialize)]
pub struct SeamCounterexample {
    pub violated_invariant_id: String,
    pub violation_detail: String,
    pub component_a_standalone_passed: bool,
    pub component_b_standalone_passed: bool,
    pub seam_obligation_passed: bool,
    pub original_step_count: usize,
    pub minimized_step_count: usize,
    pub shrink_trials: usize,
    pub minimized_operations: Vec<SeamOperation>,
    pub before_custody: PersistedCustodySnapshot,
    pub after_custody: PersistedCustodySnapshot,
    pub receipt_issued_actor: String,
    pub receipt_issued_generation: u32,
    pub active_custody_owner: String,
    pub active_custody_generation: u32,
    pub replay_token: SeamReplayToken,
    pub reproduced_on_fresh_replay: bool,
}

/// Versioned evidence output for composed-contract seam exploration.
#[derive(Debug, Clone, Serialize)]
pub struct ComposedSeamExplorationResult {
    pub schema: String,
    pub disposition: TearAssuranceDisposition,
    pub assurance_kind: TearAssuranceMethodKind,
    pub asserts_universal_production_correctness: bool,
    pub grants_validation_readiness: bool,
    pub candidate_sha: String,
    pub model_digest: String,
    pub seed: u64,
    pub scheduler: String,
    pub implementation: TearSeamImplementation,
    pub specification: ComposedContractSpecification,
    pub component_a_all_passed: bool,
    pub component_b_all_passed: bool,
    pub seam_all_passed: bool,
    pub schedules_explored: usize,
    pub transitions_executed: usize,
    pub reached_states: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample: Option<SeamCounterexample>,
    #[serde(default)]
    pub rejection_reasons: Vec<String>,
}

#[derive(Debug, Clone)]
struct SeamViolationObserved {
    failing_step_index: usize,
    invariant_id: String,
    detail: String,
    component_a_passed: bool,
    component_b_passed: bool,
    before_custody: PersistedCustodySnapshot,
    after_custody: PersistedCustodySnapshot,
    receipt_issued_actor: String,
    receipt_issued_generation: u32,
    active_custody_owner: String,
    active_custody_generation: u32,
}

struct SeamSequenceOutcome {
    steps_executed: usize,
    reached_fingerprints: BTreeSet<String>,
    component_a_all_passed: bool,
    component_b_all_passed: bool,
    violation: Option<SeamViolationObserved>,
}

fn generate_seam_schedule(
    schedule_seed: u64,
    schedule_idx: usize,
    max_steps: usize,
) -> Vec<SeamOperation> {
    let actors = ["agent-alpha", "agent-beta", "agent-gamma"];
    let mut rng = SplitMix64::new(schedule_seed);

    if schedule_idx == 0 {
        let mut ops = vec![
            SeamOperation::Claim {
                actor: "agent-alpha".into(),
                lease_seconds: 600,
            },
            SeamOperation::RecordReceipt {
                actor: "agent-alpha".into(),
                request_id: "req-seam-0".into(),
                payload_tag: "complete-v1".into(),
            },
            SeamOperation::MismatchPayloadProbe {
                actor: "agent-alpha".into(),
                request_id: "req-seam-0".into(),
                wrong_payload_tag: "tampered-v2".into(),
            },
            SeamOperation::AuthorizeViaReceipt {
                actor: "agent-alpha".into(),
                request_id: "req-seam-0".into(),
                payload_tag: "complete-v1".into(),
            },
            SeamOperation::ExpireLease,
            SeamOperation::Reclaim {
                actor: "agent-beta".into(),
                lease_seconds: 600,
            },
            SeamOperation::AuthorizeViaReceipt {
                actor: "agent-alpha".into(),
                request_id: "req-seam-0".into(),
                payload_tag: "complete-v1".into(),
            },
        ];
        ops.truncate(max_steps);
        return ops;
    }

    let mut ops = Vec::with_capacity(max_steps);
    let mut issued: Vec<(String, String, String)> = Vec::new();
    let mut req_counter = 0usize;

    for _ in 0..max_steps {
        let actor = actors[rng.choose(actors.len())].to_string();
        let choice = rng.choose(6);
        let op = match choice {
            0 => SeamOperation::Claim {
                actor,
                lease_seconds: 600,
            },
            1 => {
                req_counter += 1;
                let req_id = format!("req-seam-{schedule_idx}-{req_counter}");
                let tag = format!("payload-{req_counter}");
                issued.push((actor.clone(), req_id.clone(), tag.clone()));
                SeamOperation::RecordReceipt {
                    actor,
                    request_id: req_id,
                    payload_tag: tag,
                }
            }
            2 => SeamOperation::ExpireLease,
            3 => SeamOperation::Reclaim {
                actor,
                lease_seconds: 600,
            },
            4 => {
                if let Some((orig_actor, req_id, tag)) = issued.get(rng.choose(issued.len())) {
                    SeamOperation::AuthorizeViaReceipt {
                        actor: orig_actor.clone(),
                        request_id: req_id.clone(),
                        payload_tag: tag.clone(),
                    }
                } else {
                    SeamOperation::Claim {
                        actor,
                        lease_seconds: 600,
                    }
                }
            }
            _ => {
                if let Some((orig_actor, req_id, _)) = issued.last() {
                    SeamOperation::MismatchPayloadProbe {
                        actor: orig_actor.clone(),
                        request_id: req_id.clone(),
                        wrong_payload_tag: "wrong-payload".into(),
                    }
                } else {
                    SeamOperation::ExpireLease
                }
            }
        };
        ops.push(op);
    }
    ops
}

fn execute_seam_sequence(
    ops: &[SeamOperation],
    implementation: TearSeamImplementation,
    template_db: Option<&Path>,
) -> Result<SeamSequenceOutcome, String> {
    let tmp = tempfile::tempdir().map_err(|e| format!("seam tempdir creation failed: {e}"))?;
    let store_root = tmp.path().join(".decapod/data");
    std::fs::create_dir_all(&store_root)
        .map_err(|e| format!("seam store_root creation failed: {e}"))?;
    let db_path = todo_db_path(&store_root);
    let task_id = PILOT_TASK_ID;

    let conn = if let Some(template) = template_db {
        std::fs::copy(template, &db_path)
            .map_err(|e| format!("copy seam template db failed: {e}"))?;
        Connection::open(&db_path).map_err(|e| format!("open seam cloned db failed: {e}"))?
    } else {
        initialize_todo_db(&store_root).map_err(|e| format!("initialize_todo_db failed: {e}"))?;
        let conn = Connection::open(&db_path).map_err(|e| format!("open seam db failed: {e}"))?;
        ensure_pilot_dedupe_schema(&conn)?;
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
             VALUES(?1,'2382tp','Tear Custody Pilot Task','open','1Z','1Z',?2,'root','',0)",
            db::params![task_id, "/tear-disposable-workspace"],
        )
        .map_err(|e| format!("seed seam task failed: {e}"))?;
        conn
    };

    let mut reached_fingerprints = BTreeSet::new();
    let mut component_a_all_passed = true;
    let mut component_b_all_passed = true;
    let mut max_seen_generation: u32 = 0;

    for (step_index, op) in ops.iter().enumerate() {
        let before = read_persisted_snapshot(&conn, task_id)?;
        reached_fingerprints.insert(before.state_fingerprint());

        let mut seam_auth_event: Option<(String, u32, bool)> = None;
        let mut mismatch_refused_cleanly = true;

        match op {
            SeamOperation::Claim {
                actor,
                lease_seconds,
            } => {
                let _ = claim_task_with_lease(
                    &store_root,
                    task_id,
                    actor,
                    ClaimMode::Exclusive,
                    Some(*lease_seconds),
                    None,
                )
                .map_err(|e| format!("seam claim_task_with_lease failed: {e}"))?;
            }
            SeamOperation::RecordReceipt {
                actor,
                request_id,
                payload_tag,
            } => {
                if before.assigned_to == *actor && before.lease_generation > 0 {
                    let payload_hash = sha256_hex(format!("{actor}:{payload_tag}").as_bytes());
                    let envelope = serde_json::json!({
                        "status": "committed",
                        "issued_actor": actor,
                        "issued_generation": before.lease_generation,
                        "payload_tag": payload_tag,
                    })
                    .to_string();
                    let _ = conn.execute(
                        "INSERT OR IGNORE INTO request_dedupe(request_id, payload_hash, status, commit_marker, result_envelope, retry_after_ms_hint, created_at)
                         VALUES(?1, ?2, 'COMMITTED', ?3, ?4, NULL, '2Z')",
                        db::params![
                            request_id,
                            payload_hash,
                            format!("gen:{}", before.lease_generation),
                            envelope
                        ],
                    );
                }
            }
            SeamOperation::ExpireLease => {
                if !before.assigned_to.is_empty() && before.status == "open" {
                    conn.execute(
                        "UPDATE agents SET last_seen = '1Z' WHERE agent_id = ?1",
                        db::params![before.assigned_to],
                    )
                    .map_err(|e| format!("seam expire lease failed: {e}"))?;
                }
            }
            SeamOperation::Reclaim {
                actor,
                lease_seconds,
            } => {
                let _ = claim_task_with_lease(
                    &store_root,
                    task_id,
                    actor,
                    ClaimMode::Exclusive,
                    Some(*lease_seconds),
                    None,
                )
                .map_err(|e| format!("seam reclaim failed: {e}"))?;
            }
            SeamOperation::MismatchPayloadProbe {
                actor,
                request_id,
                wrong_payload_tag,
            } => {
                let probe_hash = sha256_hex(format!("{actor}:{wrong_payload_tag}").as_bytes());
                let existing: Option<(String, String)> = conn
                    .query_row(
                        "SELECT payload_hash, status FROM request_dedupe WHERE request_id = ?1",
                        db::params![request_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|e| format!("seam mismatch probe query failed: {e}"))?;
                if let Some((stored_hash, _)) = existing
                    && stored_hash == probe_hash
                {
                    mismatch_refused_cleanly = false;
                }
            }
            SeamOperation::AuthorizeViaReceipt {
                actor,
                request_id,
                payload_tag,
            } => {
                let expected_hash = sha256_hex(format!("{actor}:{payload_tag}").as_bytes());
                let row: Option<(String, String, String)> = conn
                    .query_row(
                        "SELECT payload_hash, status, result_envelope FROM request_dedupe WHERE request_id = ?1",
                        db::params![request_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()
                    .map_err(|e| format!("seam receipt lookup failed: {e}"))?;

                if let Some((stored_hash, status, env_raw)) = row
                    && status == "COMMITTED"
                    && stored_hash == expected_hash
                {
                    let env_json: serde_json::Value =
                        serde_json::from_str(&env_raw).unwrap_or(serde_json::Value::Null);
                    let issued_actor = env_json["issued_actor"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let issued_gen = env_json["issued_generation"].as_u64().unwrap_or(0) as u32;

                    let authorized = match implementation {
                        TearSeamImplementation::FencedDecapodSeam => {
                            // Real seam enforces live SQLite owner AND generation fence.
                            before.assigned_to == issued_actor
                                && before.lease_generation == issued_gen
                        }
                        TearSeamImplementation::BuggyUnfencedReceiptReplay => {
                            // Deliberately defective synthetic seam: trusts matching Component B
                            // COMMITTED receipt without re-checking Component A live custody fence.
                            true
                        }
                    };
                    seam_auth_event = Some((issued_actor, issued_gen, authorized));
                }
            }
        }

        let after = read_persisted_snapshot(&conn, task_id)?;
        reached_fingerprints.insert(after.state_fingerprint());

        // Independent Component A check (standalone custody store invariants).
        let comp_a_ok = after.primary_owner_rows.len() <= 1
            && (after.assigned_to.is_empty()
                || after.primary_owner_rows == vec![after.assigned_to.clone()])
            && after.lease_generation >= max_seen_generation;
        max_seen_generation = max_seen_generation.max(after.lease_generation);
        if !comp_a_ok {
            component_a_all_passed = false;
            return Ok(SeamSequenceOutcome {
                steps_executed: step_index + 1,
                reached_fingerprints,
                component_a_all_passed,
                component_b_all_passed,
                violation: Some(SeamViolationObserved {
                    failing_step_index: step_index,
                    invariant_id: INV_COMPONENT_A_SINGLE_OWNER_MONOTONIC_GEN.to_string(),
                    detail: format!(
                        "Component A custody invariant violated at step {step_index}: owners={:?}, assigned_to='{}', gen={}",
                        after.primary_owner_rows, after.assigned_to, after.lease_generation
                    ),
                    component_a_passed: false,
                    component_b_passed: mismatch_refused_cleanly,
                    before_custody: before,
                    after_custody: after.clone(),
                    receipt_issued_actor: String::new(),
                    receipt_issued_generation: 0,
                    active_custody_owner: after.assigned_to,
                    active_custody_generation: after.lease_generation,
                }),
            });
        }

        // Independent Component B check (standalone request_dedupe integrity).
        let malformed_dedupe_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM request_dedupe WHERE request_id = '' OR payload_hash = '' OR status NOT IN ('UNKNOWN', 'COMMITTED')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("component B integrity query failed: {e}"))?;
        let comp_b_ok = mismatch_refused_cleanly && malformed_dedupe_rows == 0;
        if !comp_b_ok {
            component_b_all_passed = false;
            return Ok(SeamSequenceOutcome {
                steps_executed: step_index + 1,
                reached_fingerprints,
                component_a_all_passed,
                component_b_all_passed,
                violation: Some(SeamViolationObserved {
                    failing_step_index: step_index,
                    invariant_id: INV_COMPONENT_B_RECEIPT_PAYLOAD_INTEGRITY.to_string(),
                    detail: format!(
                        "Component B dedupe integrity violated at step {step_index}: mismatch_refused_cleanly={mismatch_refused_cleanly}, malformed_rows={malformed_dedupe_rows}"
                    ),
                    component_a_passed: true,
                    component_b_passed: false,
                    before_custody: before,
                    after_custody: after.clone(),
                    receipt_issued_actor: String::new(),
                    receipt_issued_generation: 0,
                    active_custody_owner: after.assigned_to,
                    active_custody_generation: after.lease_generation,
                }),
            });
        }

        // Independent Composed Seam check (`INV-SEAM-RECEIPT-GENERATION-BOUND`).
        if let Some((issued_actor, issued_gen, authorized)) = seam_auth_event {
            let custody_still_matches =
                after.assigned_to == issued_actor && after.lease_generation == issued_gen;
            if authorized && !custody_still_matches {
                return Ok(SeamSequenceOutcome {
                    steps_executed: step_index + 1,
                    reached_fingerprints,
                    component_a_all_passed,
                    component_b_all_passed,
                    violation: Some(SeamViolationObserved {
                        failing_step_index: step_index,
                        invariant_id: INV_SEAM_RECEIPT_GENERATION_BOUND.to_string(),
                        detail: format!(
                            "Composed seam obligation violated at step {step_index}: Component A and Component B standalone checks both passed, but cached receipt from actor='{issued_actor}' at gen={issued_gen} authorized an effect while live custody belongs to owner='{}' at gen={}",
                            after.assigned_to, after.lease_generation
                        ),
                        component_a_passed: true,
                        component_b_passed: true,
                        before_custody: before,
                        after_custody: after.clone(),
                        receipt_issued_actor: issued_actor,
                        receipt_issued_generation: issued_gen,
                        active_custody_owner: after.assigned_to,
                        active_custody_generation: after.lease_generation,
                    }),
                });
            }
        }
    }

    Ok(SeamSequenceOutcome {
        steps_executed: ops.len(),
        reached_fingerprints,
        component_a_all_passed,
        component_b_all_passed,
        violation: None,
    })
}

fn minimize_seam_sequence(
    failing_ops: &[SeamOperation],
    implementation: TearSeamImplementation,
    target_invariant_id: &str,
    max_trials: usize,
    template_db: Option<&Path>,
) -> (Vec<SeamOperation>, usize, Option<SeamViolationObserved>) {
    let mut best = failing_ops.to_vec();
    let mut best_violation: Option<SeamViolationObserved> = None;
    let mut trials = 0usize;
    let mut improved = true;

    while improved && best.len() > 1 && trials < max_trials {
        improved = false;
        let mut idx = 0usize;
        while idx < best.len() && trials < max_trials {
            let mut candidate = best.clone();
            candidate.remove(idx);
            trials += 1;
            if let Ok(outcome) = execute_seam_sequence(&candidate, implementation, template_db)
                && let Some(v) = outcome.violation
                && v.invariant_id == target_invariant_id
            {
                best = candidate[..=v.failing_step_index].to_vec();
                best_violation = Some(v);
                improved = true;
                break;
            }
            idx += 1;
        }
    }

    if best_violation.is_none()
        && let Ok(outcome) = execute_seam_sequence(&best, implementation, template_db)
    {
        best_violation = outcome.violation;
    }

    (best, trials, best_violation)
}

/// Runs bounded deterministic exploration for the composed custody + dedupe seam contract.
pub fn run_composed_seam_exploration(config: &ComposedSeamConfig) -> ComposedSeamExplorationResult {
    let spec = ComposedContractSpecification::custody_receipt_seam(config.bounds.clone());

    if let Err(reasons) = config.boundary.validate_exact_replay_claim() {
        return ComposedSeamExplorationResult {
            schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
            disposition: TearAssuranceDisposition::InconclusiveOrUnsupported,
            assurance_kind: TearAssuranceMethodKind::BoundedExploration,
            asserts_universal_production_correctness: false,
            grants_validation_readiness: false,
            candidate_sha: config.candidate_sha.clone(),
            model_digest: config.model_digest.clone(),
            seed: config.seed,
            scheduler: config.scheduler.clone(),
            implementation: config.implementation,
            specification: spec,
            component_a_all_passed: false,
            component_b_all_passed: false,
            seam_all_passed: false,
            schedules_explored: 0,
            transitions_executed: 0,
            reached_states: 0,
            counterexample: None,
            rejection_reasons: reasons,
        };
    }

    if config.bounds.max_schedules == 0 || config.bounds.max_steps_per_schedule == 0 {
        return ComposedSeamExplorationResult {
            schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
            disposition: TearAssuranceDisposition::InconclusiveOrUnsupported,
            assurance_kind: TearAssuranceMethodKind::BoundedExploration,
            asserts_universal_production_correctness: false,
            grants_validation_readiness: false,
            candidate_sha: config.candidate_sha.clone(),
            model_digest: config.model_digest.clone(),
            seed: config.seed,
            scheduler: config.scheduler.clone(),
            implementation: config.implementation,
            specification: spec,
            component_a_all_passed: false,
            component_b_all_passed: false,
            seam_all_passed: false,
            schedules_explored: 0,
            transitions_executed: 0,
            reached_states: 0,
            counterexample: None,
            rejection_reasons: vec![
                "TEAR_SEAM_ZERO_BOUNDS: max_schedules and max_steps_per_schedule must be > 0"
                    .to_string(),
            ],
        };
    }

    let template_dir = match create_initialized_template_store() {
        Ok(dir) => dir,
        Err(err) => {
            return ComposedSeamExplorationResult {
                schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
                disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
                assurance_kind: TearAssuranceMethodKind::BoundedExploration,
                asserts_universal_production_correctness: false,
                grants_validation_readiness: false,
                candidate_sha: config.candidate_sha.clone(),
                model_digest: config.model_digest.clone(),
                seed: config.seed,
                scheduler: config.scheduler.clone(),
                implementation: config.implementation,
                specification: spec,
                component_a_all_passed: false,
                component_b_all_passed: false,
                seam_all_passed: false,
                schedules_explored: 0,
                transitions_executed: 0,
                reached_states: 0,
                counterexample: None,
                rejection_reasons: vec![format!("TEAR_SEAM_TEMPLATE_INIT_ERROR: {err}")],
            };
        }
    };
    let template_db_path = todo_db_path(&template_dir.path().join(".decapod/data"));

    let mut reached_states = BTreeSet::new();
    let mut schedules_explored = 0usize;
    let mut transitions_executed = 0usize;
    let mut component_a_all_passed = true;
    let mut component_b_all_passed = true;

    for schedule_idx in 0..config.bounds.max_schedules {
        let schedule_seed = derive_schedule_seed(config.seed ^ 0x2382_5ea1, schedule_idx as u64);
        let ops = generate_seam_schedule(
            schedule_seed,
            schedule_idx,
            config.bounds.max_steps_per_schedule,
        );

        match execute_seam_sequence(&ops, config.implementation, Some(&template_db_path)) {
            Ok(outcome) => {
                schedules_explored += 1;
                transitions_executed += outcome.steps_executed;
                reached_states.extend(outcome.reached_fingerprints);
                component_a_all_passed &= outcome.component_a_all_passed;
                component_b_all_passed &= outcome.component_b_all_passed;

                if let Some(violation) = outcome.violation {
                    let failing_prefix = ops[..=violation.failing_step_index].to_vec();
                    let (minimized_ops, shrink_trials, min_violation) = minimize_seam_sequence(
                        &failing_prefix,
                        config.implementation,
                        &violation.invariant_id,
                        config.bounds.max_shrink_trials,
                        Some(&template_db_path),
                    );
                    let final_v = min_violation.unwrap_or(violation);
                    let replay_token = match SeamReplayToken::build(config, minimized_ops.clone()) {
                        Ok(tok) => tok,
                        Err(err) => {
                            return ComposedSeamExplorationResult {
                                schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
                                disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
                                assurance_kind: TearAssuranceMethodKind::BoundedExploration,
                                asserts_universal_production_correctness: false,
                                grants_validation_readiness: false,
                                candidate_sha: config.candidate_sha.clone(),
                                model_digest: config.model_digest.clone(),
                                seed: config.seed,
                                scheduler: config.scheduler.clone(),
                                implementation: config.implementation,
                                specification: spec,
                                component_a_all_passed,
                                component_b_all_passed,
                                seam_all_passed: false,
                                schedules_explored,
                                transitions_executed,
                                reached_states: reached_states.len(),
                                counterexample: None,
                                rejection_reasons: vec![err],
                            };
                        }
                    };

                    let fresh_replay =
                        replay_composed_seam_token(&replay_token.token, &config.boundary);
                    let reproduced_on_fresh_replay = fresh_replay.as_ref().is_ok_and(|res| {
                        res.disposition == TearAssuranceDisposition::CounterexampleObserved
                            && res.counterexample.as_ref().is_some_and(|cx| {
                                cx.violated_invariant_id == final_v.invariant_id
                                    && cx.component_a_standalone_passed
                                        == final_v.component_a_passed
                                    && cx.component_b_standalone_passed
                                        == final_v.component_b_passed
                            })
                    });

                    return ComposedSeamExplorationResult {
                        schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
                        disposition: TearAssuranceDisposition::CounterexampleObserved,
                        assurance_kind: TearAssuranceMethodKind::BoundedExploration,
                        asserts_universal_production_correctness: false,
                        grants_validation_readiness: false,
                        candidate_sha: config.candidate_sha.clone(),
                        model_digest: config.model_digest.clone(),
                        seed: config.seed,
                        scheduler: config.scheduler.clone(),
                        implementation: config.implementation,
                        specification: spec,
                        component_a_all_passed: final_v.component_a_passed,
                        component_b_all_passed: final_v.component_b_passed,
                        seam_all_passed: false,
                        schedules_explored,
                        transitions_executed,
                        reached_states: reached_states.len(),
                        counterexample: Some(SeamCounterexample {
                            violated_invariant_id: final_v.invariant_id,
                            violation_detail: final_v.detail,
                            component_a_standalone_passed: final_v.component_a_passed,
                            component_b_standalone_passed: final_v.component_b_passed,
                            seam_obligation_passed: false,
                            original_step_count: failing_prefix.len(),
                            minimized_step_count: minimized_ops.len(),
                            shrink_trials,
                            minimized_operations: minimized_ops,
                            before_custody: final_v.before_custody,
                            after_custody: final_v.after_custody,
                            receipt_issued_actor: final_v.receipt_issued_actor,
                            receipt_issued_generation: final_v.receipt_issued_generation,
                            active_custody_owner: final_v.active_custody_owner,
                            active_custody_generation: final_v.active_custody_generation,
                            replay_token,
                            reproduced_on_fresh_replay,
                        }),
                        rejection_reasons: Vec::new(),
                    };
                }
            }
            Err(err) => {
                return ComposedSeamExplorationResult {
                    schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
                    disposition: TearAssuranceDisposition::InfrastructureOrUsageFailure,
                    assurance_kind: TearAssuranceMethodKind::BoundedExploration,
                    asserts_universal_production_correctness: false,
                    grants_validation_readiness: false,
                    candidate_sha: config.candidate_sha.clone(),
                    model_digest: config.model_digest.clone(),
                    seed: config.seed,
                    scheduler: config.scheduler.clone(),
                    implementation: config.implementation,
                    specification: spec,
                    component_a_all_passed,
                    component_b_all_passed,
                    seam_all_passed: false,
                    schedules_explored,
                    transitions_executed,
                    reached_states: reached_states.len(),
                    counterexample: None,
                    rejection_reasons: vec![format!("TEAR_SEAM_EXEC_ERROR: {err}")],
                };
            }
        }
    }

    ComposedSeamExplorationResult {
        schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
        disposition: TearAssuranceDisposition::BoundedExplorationNoCounterexample,
        assurance_kind: TearAssuranceMethodKind::BoundedExploration,
        asserts_universal_production_correctness: false,
        grants_validation_readiness: false,
        candidate_sha: config.candidate_sha.clone(),
        model_digest: config.model_digest.clone(),
        seed: config.seed,
        scheduler: config.scheduler.clone(),
        implementation: config.implementation,
        specification: spec,
        component_a_all_passed,
        component_b_all_passed,
        seam_all_passed: true,
        schedules_explored,
        transitions_executed,
        reached_states: reached_states.len(),
        counterexample: None,
        rejection_reasons: Vec::new(),
    }
}

/// Replays a preserved composed-contract seam counterexample token inside a fresh
/// isolated disposable SQLite store.
pub fn replay_composed_seam_token(
    token_str: &str,
    boundary: &TearDeterminismBoundary,
) -> Result<ComposedSeamExplorationResult, String> {
    if let Err(reasons) = boundary.validate_exact_replay_claim() {
        return Err(format!(
            "TEAR_SEAM_UNCONTROLLED_BOUNDARY: {}",
            reasons.join("; ")
        ));
    }
    let decoded = SeamReplayToken::decode(token_str)?;
    let spec = ComposedContractSpecification::custody_receipt_seam(decoded.bounds.clone());
    let outcome =
        execute_seam_sequence(&decoded.minimized_operations, decoded.implementation, None)?;

    let (disposition, seam_all_passed, counterexample) = if let Some(v) = outcome.violation {
        let cx = SeamCounterexample {
            violated_invariant_id: v.invariant_id,
            violation_detail: v.detail,
            component_a_standalone_passed: v.component_a_passed,
            component_b_standalone_passed: v.component_b_passed,
            seam_obligation_passed: false,
            original_step_count: decoded.minimized_operations.len(),
            minimized_step_count: decoded.minimized_operations.len(),
            shrink_trials: 0,
            minimized_operations: decoded.minimized_operations.clone(),
            before_custody: v.before_custody,
            after_custody: v.after_custody,
            receipt_issued_actor: v.receipt_issued_actor,
            receipt_issued_generation: v.receipt_issued_generation,
            active_custody_owner: v.active_custody_owner,
            active_custody_generation: v.active_custody_generation,
            replay_token: decoded.clone(),
            reproduced_on_fresh_replay: true,
        };
        (
            TearAssuranceDisposition::CounterexampleObserved,
            false,
            Some(cx),
        )
    } else {
        (
            TearAssuranceDisposition::BoundedExplorationNoCounterexample,
            true,
            None,
        )
    };

    Ok(ComposedSeamExplorationResult {
        schema: TEAR_COMPOSED_SEAM_SCHEMA.to_string(),
        disposition,
        assurance_kind: TearAssuranceMethodKind::BoundedExploration,
        asserts_universal_production_correctness: false,
        grants_validation_readiness: false,
        candidate_sha: decoded.candidate_sha,
        model_digest: decoded.model_digest,
        seed: decoded.seed,
        scheduler: decoded.scheduler,
        implementation: decoded.implementation,
        specification: spec,
        component_a_all_passed: outcome.component_a_all_passed,
        component_b_all_passed: outcome.component_b_all_passed,
        seam_all_passed,
        schedules_explored: 1,
        transitions_executed: outcome.steps_executed,
        reached_states: outcome.reached_fingerprints.len(),
        counterexample,
        rejection_reasons: Vec::new(),
    })
}
