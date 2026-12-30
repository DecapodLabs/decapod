//! Bounded executable concurrency state-machine qualification and production-linked
//! regression suite for DecapodLabs/decapod#2174.
//!
//! This test-only verification module models composed repository-scoped governance
//! transitions (concurrent clients, monotonic custody generation fences, stable logical
//! operation IDs with finite deduplication windows, commit-before-ack loss, crash after
//! effect before receipt, authorized lease takeover/revocation, delayed/duplicate
//! responses, dependent resource retention, and concurrent TOCTOU cleanup collectors).
//!
//! It verifies all five #2174 invariants across both bounded exhaustive BFS exploration
//! and deterministic seeded adversarial schedule exploration, proves non-vacuous coverage
//! of every modeled transition, catches four intentionally broken negative-control models
//! with replayable minimal counterexample traces, and translates those composed races into
//! deterministic Rust/SQLite production regressions against real Decapod stores.

use decapod::core::db::{self, Connection};
use decapod::core::store::{Store, StoreKind};
use decapod::core::todo::{
    ClaimMode, claim_task, claim_task_with_lease, comment_task_with_expected_revision,
    edit_task_with_expected_revision, get_task, initialize_todo_db, renew_claim_lease,
    todo_db_path, update_status, yield_claim_lease,
};
use decapod::core::workspace;
use decapod::core::workspace_lifecycle;
use decapod::plugins::knowledge::{
    AddKnowledgeParams, KnowledgeConflictPolicy, add_scoped_knowledge,
    add_scoped_knowledge_conditional, get_knowledge, supersede_knowledge,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;
use tempfile::TempDir;

// ============================================================================
// 1. Explicit Source Mapping & Abstraction Boundaries
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct SourceMappingEntry {
    transition: &'static str,
    production_symbol: &'static str,
    abstraction_boundary: &'static str,
}

const MODEL_SOURCE_MAPPING: &[SourceMappingEntry] = &[
    SourceMappingEntry {
        transition: "ClientClaim",
        production_symbol: "src/decapod/core/todo.rs::claim_task_with_lease",
        abstraction_boundary: "Models exclusive lease acquisition and monotonic generation fence; excludes shared secondary claims.",
    },
    SourceMappingEntry {
        transition: "ClientRenewLease",
        production_symbol: "src/decapod/core/todo.rs::renew_claim_lease",
        abstraction_boundary: "Models owner-fenced heartbeat extension; assumes discrete logical epochs instead of wall-clock skew.",
    },
    SourceMappingEntry {
        transition: "AdvanceClock",
        production_symbol: "src/decapod/core/fleet_coord.rs::lease_state / lease_allows_reclaim",
        abstraction_boundary: "Models discrete epoch advancement governing lease expiry, dedupe TTL, and evidence retention.",
    },
    SourceMappingEntry {
        transition: "AuthorizedTakeoverOrRevoke",
        production_symbol: "src/decapod/core/todo.rs::claim_task_with_lease (reclaim) / handoff_task_as / release_task_as_actor",
        abstraction_boundary: "Models expiry-authorized reclaim and explicit custody handoff incrementing lease_generation.",
    },
    SourceMappingEntry {
        transition: "ClientSubmitMutation",
        production_symbol: "src/decapod/core/group_broker.rs::dedupe_lookup + dedupe_store (UNKNOWN pre-exec)",
        abstraction_boundary: "Persists UNKNOWN before execution; binds request_id to (subject, scope, generation, payload_hash).",
    },
    SourceMappingEntry {
        transition: "CommitMutationAndAck",
        production_symbol: "src/decapod/core/broker.rs::DbBroker::with_transaction + group_broker.rs::dedupe_store (COMMITTED)",
        abstraction_boundary: "Models atomic SQLite commit plus durable COMMITTED receipt and normal client acknowledgement.",
    },
    SourceMappingEntry {
        transition: "CommitMutationLoseAck",
        production_symbol: "src/decapod/core/group_broker.rs::BROKER_UNKNOWN (commit-before-ack loss)",
        abstraction_boundary: "Models transport disconnect after SQLite commit and before caller receives the receipt envelope.",
    },
    SourceMappingEntry {
        transition: "CrashAfterEffectBeforeReceipt",
        production_symbol: "src/decapod/core/group_broker.rs::BROKER_EXECUTION_STARTED_OUTCOME_UNKNOWN",
        abstraction_boundary: "Models process kill after state commit but before final COMMITTED dedupe record is written.",
    },
    SourceMappingEntry {
        transition: "DeliverDelayedOrDuplicateResponse",
        production_symbol: "src/decapod/core/group_broker.rs::apply_response (reordered/duplicate delivery)",
        abstraction_boundary: "Models late or duplicated response frames arriving after client retry or takeover.",
    },
    SourceMappingEntry {
        transition: "ClientRetryMutation",
        production_symbol: "src/decapod/core/group_broker.rs::dedupe_lookup (exact replay vs BROKER_DEDUPE_PAYLOAD_MISMATCH)",
        abstraction_boundary: "Models bounded client retry with identical or altered payload under finite dedupe retention.",
    },
    SourceMappingEntry {
        transition: "ReconcileUnknownEffect",
        production_symbol: "src/decapod/core/broker.rs::DbBroker::verify_replay + todo.rs::get_task",
        abstraction_boundary: "Models authoritative state readback settling UNKNOWN into COMMITTED or definitively NOT_COMMITTED.",
    },
    SourceMappingEntry {
        transition: "ReadHistoricalReceipt",
        production_symbol: "src/decapod/core/todo.rs::get_task + SQLite events readback",
        abstraction_boundary: "Read-only inspection of historical committed receipts; never grants write or execution authority.",
    },
    SourceMappingEntry {
        transition: "CompleteAndRetireCustody",
        production_symbol: "src/decapod/core/todo.rs::yield_claim_lease + update_status (done)",
        abstraction_boundary: "Models authorized custody retirement and completion transition to done.",
    },
    SourceMappingEntry {
        transition: "SetResourceDependency",
        production_symbol: "src/decapod/core/fleet_coord.rs::evaluate_dependency_readiness / dirty checkout protection",
        abstraction_boundary: "Models active dependent workstream or uncommitted local state pinning workspace retention.",
    },
    SourceMappingEntry {
        transition: "CollectorPlanCleanup",
        production_symbol: "src/decapod/core/workspace.rs::prune_workspaces_report (planning snapshot)",
        abstraction_boundary: "Models concurrent collector taking a planning-time snapshot before acquiring effect-time lock.",
    },
    SourceMappingEntry {
        transition: "CollectorExecuteCleanup",
        production_symbol: "src/decapod/core/workspace_lifecycle.rs::OwnedWorkspace::verify + remove (effect boundary)",
        abstraction_boundary: "Rechecks generation, custody, live dependencies, uncertain effects, and retention before removal; preserves git clone --no-local.",
    },
    SourceMappingEntry {
        transition: "ServiceOutageToggle",
        production_symbol: "src/decapod/core/group_broker.rs::run_unix_broker (bounded connection recovery)",
        abstraction_boundary: "Models transport availability as one boolean. The broker retries before connection or elects a leader within the request deadline. The model does not simulate a hosted outage.",
    },
    SourceMappingEntry {
        transition: "ExpireDedupeEntries",
        production_symbol: "src/decapod/core/group_broker.rs::dedupe_lookup and dedupe_store (request_dedupe in decapod.db)",
        abstraction_boundary: "Epoch-based expiry is a model-only bound. The Local broker stores durable rows and does not implement the modeled expiry transition.",
    },
];

// ============================================================================
// 2. Bounded Executable Concurrency State Machine
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ClientId {
    ClientA,
    ClientB,
}

impl ClientId {
    fn index(self) -> usize {
        match self {
            Self::ClientA => 0,
            Self::ClientB => 1,
        }
    }

    fn other(self) -> Self {
        match self {
            Self::ClientA => Self::ClientB,
            Self::ClientB => Self::ClientA,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CollectorId {
    CollectorA,
    CollectorB,
}

impl CollectorId {
    fn index(self) -> usize {
        match self {
            Self::CollectorA => 0,
            Self::CollectorB => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum FaultMode {
    /// Clean production-aligned protocol model: all five invariants must hold.
    Clean,
    /// Negative Control A: collector trusts planning-time eligibility without rechecking
    /// custody/generation/dependencies at the actual delete effect boundary.
    ToctouPlanTimeGc,
    /// Negative Control B: client retries after commit-before-ack loss without enforcing
    /// logical op_id/payload_hash deduplication on the server.
    BlindRetryAfterAckLoss,
    /// Negative Control C: server fails to verify expected_gen == task_gen at commit
    /// time after authorized lease takeover.
    StaleFenceBypass,
    /// Negative Control D: a resolved/unrelated unknown-effect latch is never cleared
    /// during reconciliation, permanently wedging eligible retirement.
    OverConservativeLivenessDeadlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum InvariantKind {
    NoAcknowledgedLoss,
    NoDuplicateEffect,
    FencedCustody,
    SafeReclamation,
    ConditionalLiveness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ModelLeaseState {
    Unclaimed,
    Active {
        owner: ClientId,
        generation: u32,
        expires_at: u32,
    },
    Expired {
        last_owner: ClientId,
        generation: u32,
    },
    Completed {
        final_owner: ClientId,
        generation: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum OpObservation {
    Absent,
    NotYetObserved,
    UnknownAfterEffect,
    AckLost,
    Acknowledged(u64),
    FailedDefinitive,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct InFlightOp {
    op_id: u8,
    actor: ClientId,
    subject: u8,
    scope: u8,
    expected_gen: u32,
    payload_hash: u8,
    retry_count: u8,
    observation: OpObservation,
    committed_seq: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum DedupeOutcome {
    Unknown,
    Committed(u64),
    NotCommitted,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct DedupeEntry {
    subject: u8,
    scope: u8,
    expected_gen: u32,
    payload_hash: u8,
    outcome: DedupeOutcome,
    expires_at_epoch: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct AuthoritativeEffect {
    effect_seq: u64,
    op_id: u8,
    actor: ClientId,
    subject: u8,
    scope: u8,
    committed_gen: u32,
    payload_hash: u8,
    evidence_retained_until: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct DelayedResponse {
    op_id: u8,
    actor: ClientId,
    effect_seq: u64,
    delivered_count: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct CleanupPlan {
    planned_task_gen: u32,
    planned_res_gen: u32,
    planned_eligible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct ResourceState {
    res_gen: u32,
    clone_no_local_isolated: bool,
    has_live_dependency: bool,
    has_uncertain_effect: bool,
    evidence_retained_until: u32,
    reclaimed: bool,
    reclaim_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct GovernanceModelState {
    epoch: u32,
    service_available: bool,
    task_gen: u32,
    lease_state: ModelLeaseState,
    client_known_gen: [u32; 2],
    next_effect_seq: u64,
    ops: BTreeMap<u8, InFlightOp>,
    dedupe: BTreeMap<u8, DedupeEntry>,
    effects: Vec<AuthoritativeEffect>,
    acknowledged_ops: BTreeMap<u8, u64>,
    delayed_responses: Vec<DelayedResponse>,
    resource: ResourceState,
    collector_plans: [Option<CleanupPlan>; 2],
    historical_readbacks: u32,
    rejected_payload_mismatches: u32,
    rejected_stale_fences: u32,
    unrelated_uncertainty_latch: bool,
}

impl GovernanceModelState {
    fn initial() -> Self {
        Self {
            epoch: 1,
            service_available: true,
            task_gen: 0,
            lease_state: ModelLeaseState::Unclaimed,
            client_known_gen: [0, 0],
            next_effect_seq: 1,
            ops: BTreeMap::new(),
            dedupe: BTreeMap::new(),
            effects: Vec::new(),
            acknowledged_ops: BTreeMap::new(),
            delayed_responses: Vec::new(),
            resource: ResourceState {
                res_gen: 1,
                clone_no_local_isolated: true,
                has_live_dependency: false,
                has_uncertain_effect: false,
                evidence_retained_until: 0,
                reclaimed: false,
                reclaim_count: 0,
            },
            collector_plans: [None, None],
            historical_readbacks: 0,
            rejected_payload_mismatches: 0,
            rejected_stale_fences: 0,
            unrelated_uncertainty_latch: false,
        }
    }

    fn op_observation(&self, op_id: u8) -> OpObservation {
        self.ops
            .get(&op_id)
            .map(|op| op.observation)
            .unwrap_or(OpObservation::Absent)
    }

    fn has_any_unknown_op(&self) -> bool {
        self.ops.values().any(|op| {
            matches!(
                op.observation,
                OpObservation::NotYetObserved
                    | OpObservation::UnknownAfterEffect
                    | OpObservation::AckLost
            )
        }) || self
            .dedupe
            .values()
            .any(|d| d.outcome == DedupeOutcome::Unknown)
    }

    fn is_reclaim_eligible_now(&self) -> bool {
        matches!(self.lease_state, ModelLeaseState::Completed { .. })
            && !self.resource.reclaimed
            && !self.resource.has_live_dependency
            && !self.resource.has_uncertain_effect
            && !self.has_any_unknown_op()
            && self.epoch >= self.resource.evidence_retained_until
            && self.resource.clone_no_local_isolated
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum ModelAction {
    ClientClaim {
        actor: ClientId,
    },
    ClientRenewLease {
        actor: ClientId,
        cached_gen: u32,
    },
    AdvanceClock,
    AuthorizedTakeoverOrRevoke {
        new_owner: ClientId,
    },
    ClientSubmitMutation {
        actor: ClientId,
        op_id: u8,
        payload_hash: u8,
        cached_gen: u32,
    },
    CommitMutationAndAck {
        op_id: u8,
    },
    CommitMutationLoseAck {
        op_id: u8,
    },
    CrashAfterEffectBeforeReceipt {
        op_id: u8,
    },
    DeliverDelayedOrDuplicateResponse {
        idx: usize,
    },
    ClientRetryMutation {
        actor: ClientId,
        op_id: u8,
        payload_hash: u8,
        cached_gen: u32,
    },
    ReconcileUnknownEffect {
        op_id: u8,
    },
    ReadHistoricalReceipt {
        actor: ClientId,
        op_id: u8,
    },
    CompleteAndRetireCustody {
        actor: ClientId,
        cached_gen: u32,
    },
    SetResourceDependency {
        active: bool,
    },
    CollectorPlanCleanup {
        collector: CollectorId,
    },
    CollectorExecuteCleanup {
        collector: CollectorId,
    },
    ServiceOutageToggle,
    ExpireDedupeEntries,
}

impl ModelAction {
    fn kind_name(self) -> &'static str {
        match self {
            Self::ClientClaim { .. } => "ClientClaim",
            Self::ClientRenewLease { .. } => "ClientRenewLease",
            Self::AdvanceClock => "AdvanceClock",
            Self::AuthorizedTakeoverOrRevoke { .. } => "AuthorizedTakeoverOrRevoke",
            Self::ClientSubmitMutation { .. } => "ClientSubmitMutation",
            Self::CommitMutationAndAck { .. } => "CommitMutationAndAck",
            Self::CommitMutationLoseAck { .. } => "CommitMutationLoseAck",
            Self::CrashAfterEffectBeforeReceipt { .. } => "CrashAfterEffectBeforeReceipt",
            Self::DeliverDelayedOrDuplicateResponse { .. } => "DeliverDelayedOrDuplicateResponse",
            Self::ClientRetryMutation { .. } => "ClientRetryMutation",
            Self::ReconcileUnknownEffect { .. } => "ReconcileUnknownEffect",
            Self::ReadHistoricalReceipt { .. } => "ReadHistoricalReceipt",
            Self::CompleteAndRetireCustody { .. } => "CompleteAndRetireCustody",
            Self::SetResourceDependency { .. } => "SetResourceDependency",
            Self::CollectorPlanCleanup { .. } => "CollectorPlanCleanup",
            Self::CollectorExecuteCleanup { .. } => "CollectorExecuteCleanup",
            Self::ServiceOutageToggle => "ServiceOutageToggle",
            Self::ExpireDedupeEntries => "ExpireDedupeEntries",
        }
    }
}

#[derive(Debug, Clone)]
struct Violation {
    invariant: InvariantKind,
    detail: String,
    trace: Vec<ModelAction>,
}

#[derive(Debug, Clone, Copy)]
struct ExplorationBounds {
    max_depth: usize,
    max_states: usize,
    max_epoch: u32,
    max_ops: u8,
    lease_ttl_epochs: u32,
    dedupe_ttl_epochs: u32,
    evidence_retention_epochs: u32,
    max_retries: u8,
}

impl Default for ExplorationBounds {
    fn default() -> Self {
        Self {
            max_depth: 10,
            max_states: 12_000,
            max_epoch: 6,
            max_ops: 2,
            lease_ttl_epochs: 1,
            dedupe_ttl_epochs: 2,
            evidence_retention_epochs: 1,
            max_retries: 2,
        }
    }
}

#[derive(Debug, Clone)]
struct ExplorationReport {
    states_explored: usize,
    transitions_executed: usize,
    schedules_explored: usize,
    transition_coverage: BTreeMap<&'static str, usize>,
    liveness_checks_passed: usize,
    violation: Option<Violation>,
    elapsed_ms: u128,
}

fn enabled_actions(state: &GovernanceModelState, bounds: ExplorationBounds) -> Vec<ModelAction> {
    let mut actions = Vec::new();

    // Service outage toggle (bounded so we explore both outages and recoveries)
    actions.push(ModelAction::ServiceOutageToggle);

    // Clock progression (bounded)
    if state.epoch < bounds.max_epoch {
        actions.push(ModelAction::AdvanceClock);
    }

    // Dedupe window eviction whenever any entry has expired
    if state
        .dedupe
        .values()
        .any(|e| state.epoch >= e.expires_at_epoch)
    {
        actions.push(ModelAction::ExpireDedupeEntries);
    }

    // Dependency toggle while resource exists
    if !state.resource.reclaimed {
        actions.push(ModelAction::SetResourceDependency {
            active: !state.resource.has_live_dependency,
        });
    }

    // Claims, renewals, takeovers, completions
    for actor in [ClientId::ClientA, ClientId::ClientB] {
        if matches!(state.lease_state, ModelLeaseState::Unclaimed) {
            actions.push(ModelAction::ClientClaim { actor });
        }
        let known_gen = state.client_known_gen[actor.index()];
        if known_gen > 0 {
            actions.push(ModelAction::ClientRenewLease {
                actor,
                cached_gen: known_gen,
            });
            actions.push(ModelAction::CompleteAndRetireCustody {
                actor,
                cached_gen: known_gen,
            });
        }
        if matches!(
            state.lease_state,
            ModelLeaseState::Expired { .. } | ModelLeaseState::Active { .. }
        ) {
            actions.push(ModelAction::AuthorizedTakeoverOrRevoke { new_owner: actor });
        }

        // Submit new mutation op_id (1..=bounds.max_ops)
        if known_gen > 0 {
            for op_id in 1..=bounds.max_ops {
                if !state.ops.contains_key(&op_id) {
                    actions.push(ModelAction::ClientSubmitMutation {
                        actor,
                        op_id,
                        payload_hash: op_id,
                        cached_gen: known_gen,
                    });
                }
            }
        }
    }

    // In-flight op transitions: commit+ack, commit+lose_ack, crash-after-effect, retry, reconcile, readback
    for (&op_id, op) in &state.ops {
        if op.observation == OpObservation::NotYetObserved && op.committed_seq.is_none() {
            actions.push(ModelAction::CommitMutationAndAck { op_id });
            actions.push(ModelAction::CommitMutationLoseAck { op_id });
            actions.push(ModelAction::CrashAfterEffectBeforeReceipt { op_id });
        }
        if matches!(
            op.observation,
            OpObservation::AckLost | OpObservation::UnknownAfterEffect
        ) {
            actions.push(ModelAction::ReconcileUnknownEffect { op_id });
        }
        if op.retry_count < bounds.max_retries
            && matches!(
                op.observation,
                OpObservation::AckLost
                    | OpObservation::UnknownAfterEffect
                    | OpObservation::Acknowledged(_)
            )
        {
            // Retry with exact same payload
            actions.push(ModelAction::ClientRetryMutation {
                actor: op.actor,
                op_id,
                payload_hash: op.payload_hash,
                cached_gen: state.client_known_gen[op.actor.index()],
            });
            // Retry with altered payload under the same op_id (must be rejected!)
            actions.push(ModelAction::ClientRetryMutation {
                actor: op.actor,
                op_id,
                payload_hash: op.payload_hash.wrapping_add(10),
                cached_gen: state.client_known_gen[op.actor.index()],
            });
        }
        if op.committed_seq.is_some() {
            actions.push(ModelAction::ReadHistoricalReceipt {
                actor: op.actor,
                op_id,
            });
            actions.push(ModelAction::ReadHistoricalReceipt {
                actor: op.actor.other(),
                op_id,
            });
        }
    }

    // Delayed/duplicate response delivery
    for (idx, resp) in state.delayed_responses.iter().enumerate() {
        if resp.delivered_count < 2 {
            actions.push(ModelAction::DeliverDelayedOrDuplicateResponse { idx });
        }
    }

    // Concurrent collectors: plan and execute
    for collector in [CollectorId::CollectorA, CollectorId::CollectorB] {
        if !state.resource.reclaimed {
            actions.push(ModelAction::CollectorPlanCleanup { collector });
        }
        if state.collector_plans[collector.index()].is_some() {
            actions.push(ModelAction::CollectorExecuteCleanup { collector });
        }
    }

    actions
}

fn apply_action(
    prev: &GovernanceModelState,
    action: ModelAction,
    fault: FaultMode,
    bounds: ExplorationBounds,
) -> GovernanceModelState {
    let mut next = prev.clone();

    match action {
        ModelAction::ServiceOutageToggle => {
            next.service_available = !next.service_available;
        }
        ModelAction::AdvanceClock => {
            if next.epoch < bounds.max_epoch {
                next.epoch += 1;
                if let ModelLeaseState::Active {
                    owner,
                    generation,
                    expires_at,
                } = next.lease_state
                    && next.epoch >= expires_at
                {
                    next.lease_state = ModelLeaseState::Expired {
                        last_owner: owner,
                        generation,
                    };
                }
            }
        }
        ModelAction::ExpireDedupeEntries => {
            let now = next.epoch;
            // Only expire settled entries whose TTL elapsed; never discard live UNKNOWN records.
            next.dedupe.retain(|_, entry| {
                entry.outcome == DedupeOutcome::Unknown || now < entry.expires_at_epoch
            });
        }
        ModelAction::SetResourceDependency { active } => {
            if !next.resource.reclaimed {
                next.resource.has_live_dependency = active;
            }
        }
        ModelAction::ClientClaim { actor } => {
            if !next.service_available {
                return next;
            }
            if matches!(next.lease_state, ModelLeaseState::Unclaimed) {
                next.task_gen += 1;
                next.lease_state = ModelLeaseState::Active {
                    owner: actor,
                    generation: next.task_gen,
                    expires_at: next.epoch + bounds.lease_ttl_epochs,
                };
                next.client_known_gen[actor.index()] = next.task_gen;
                // Re-allocating active work invalidates prior resource generation if previously reclaimed
                next.resource.res_gen += 1;
            }
        }
        ModelAction::ClientRenewLease { actor, cached_gen } => {
            if !next.service_available {
                return next;
            }
            if let ModelLeaseState::Active {
                owner, generation, ..
            } = next.lease_state
            {
                if owner == actor && cached_gen == generation && generation == next.task_gen {
                    next.lease_state = ModelLeaseState::Active {
                        owner,
                        generation,
                        expires_at: next.epoch + bounds.lease_ttl_epochs,
                    };
                } else {
                    next.rejected_stale_fences += 1;
                }
            } else {
                next.rejected_stale_fences += 1;
            }
        }
        ModelAction::AuthorizedTakeoverOrRevoke { new_owner } => {
            if !next.service_available {
                return next;
            }
            match next.lease_state {
                ModelLeaseState::Expired { .. } => {
                    // Expiry-authorized reclaim increments generation fence
                    next.task_gen += 1;
                    next.lease_state = ModelLeaseState::Active {
                        owner: new_owner,
                        generation: next.task_gen,
                        expires_at: next.epoch + bounds.lease_ttl_epochs,
                    };
                    next.client_known_gen[new_owner.index()] = next.task_gen;
                }
                ModelLeaseState::Active { owner, .. } if owner != new_owner => {
                    // Authorized explicit handoff to peer increments generation fence
                    next.task_gen += 1;
                    next.lease_state = ModelLeaseState::Active {
                        owner: new_owner,
                        generation: next.task_gen,
                        expires_at: next.epoch + bounds.lease_ttl_epochs,
                    };
                    next.client_known_gen[new_owner.index()] = next.task_gen;
                }
                _ => {}
            }
        }
        ModelAction::ClientSubmitMutation {
            actor,
            op_id,
            payload_hash,
            cached_gen,
        } => {
            if !next.service_available || next.ops.contains_key(&op_id) {
                return next;
            }
            let fence_ok = matches!(
                next.lease_state,
                ModelLeaseState::Active { owner, generation, .. }
                    if owner == actor && generation == next.task_gen && cached_gen == generation
            );
            let allow = match fault {
                FaultMode::StaleFenceBypass => {
                    // BUG: permits stale cached_gen < task_gen after authorized takeover
                    // as long as the lease is Active and caller previously held a valid fence
                    matches!(next.lease_state, ModelLeaseState::Active { .. })
                        && cached_gen > 0
                        && cached_gen <= next.task_gen
                }
                _ => fence_ok,
            };
            if !allow {
                next.rejected_stale_fences += 1;
                return next;
            }
            // Persist UNKNOWN before execution (mirrors group_broker::dedupe_store pre-exec)
            next.dedupe.insert(
                op_id,
                DedupeEntry {
                    subject: 1,
                    scope: 1,
                    expected_gen: cached_gen,
                    payload_hash,
                    outcome: DedupeOutcome::Unknown,
                    expires_at_epoch: next.epoch + bounds.dedupe_ttl_epochs,
                },
            );
            next.ops.insert(
                op_id,
                InFlightOp {
                    op_id,
                    actor,
                    subject: 1,
                    scope: 1,
                    expected_gen: cached_gen,
                    payload_hash,
                    retry_count: 0,
                    observation: OpObservation::NotYetObserved,
                    committed_seq: None,
                },
            );
            next.resource.has_uncertain_effect = true;
        }
        ModelAction::CommitMutationAndAck { op_id } => {
            if !next.service_available {
                return next;
            }
            let Some(op) = next.ops.get(&op_id).cloned() else {
                return next;
            };
            if op.observation != OpObservation::NotYetObserved || op.committed_seq.is_some() {
                return next;
            }
            // Recheck custody fence at exact authoritative commit boundary
            let fence_ok = matches!(
                next.lease_state,
                ModelLeaseState::Active { owner, generation, .. }
                    if owner == op.actor && generation == next.task_gen && op.expected_gen == generation
            );
            let stale_bypass = fault == FaultMode::StaleFenceBypass
                && matches!(next.lease_state, ModelLeaseState::Active { .. })
                && op.expected_gen < next.task_gen;
            if !(fence_ok || stale_bypass) {
                if let Some(d) = next.dedupe.get_mut(&op_id) {
                    d.outcome = DedupeOutcome::NotCommitted;
                }
                if let Some(m) = next.ops.get_mut(&op_id) {
                    m.observation = OpObservation::FailedDefinitive;
                }
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
                next.rejected_stale_fences += 1;
                return next;
            }
            let seq = next.next_effect_seq;
            next.next_effect_seq += 1;
            let retain_until = next.epoch + bounds.evidence_retention_epochs;
            next.effects.push(AuthoritativeEffect {
                effect_seq: seq,
                op_id,
                actor: op.actor,
                subject: op.subject,
                scope: op.scope,
                committed_gen: op.expected_gen,
                payload_hash: op.payload_hash,
                evidence_retained_until: retain_until,
            });
            next.resource.evidence_retained_until =
                next.resource.evidence_retained_until.max(retain_until);
            if let Some(d) = next.dedupe.get_mut(&op_id) {
                d.outcome = DedupeOutcome::Committed(seq);
                d.expires_at_epoch = next.epoch + bounds.dedupe_ttl_epochs;
            }
            if let Some(m) = next.ops.get_mut(&op_id) {
                m.committed_seq = Some(seq);
                m.observation = OpObservation::Acknowledged(seq);
            }
            next.acknowledged_ops.insert(op_id, seq);
            next.resource.has_uncertain_effect = next.has_any_unknown_op();
        }
        ModelAction::CommitMutationLoseAck { op_id } => {
            if !next.service_available {
                return next;
            }
            let Some(op) = next.ops.get(&op_id).cloned() else {
                return next;
            };
            if op.observation != OpObservation::NotYetObserved || op.committed_seq.is_some() {
                return next;
            }
            let fence_ok = matches!(
                next.lease_state,
                ModelLeaseState::Active { owner, generation, .. }
                    if owner == op.actor && generation == next.task_gen && op.expected_gen == generation
            );
            let stale_bypass = fault == FaultMode::StaleFenceBypass
                && matches!(next.lease_state, ModelLeaseState::Active { .. })
                && op.expected_gen < next.task_gen;
            if !(fence_ok || stale_bypass) {
                if let Some(d) = next.dedupe.get_mut(&op_id) {
                    d.outcome = DedupeOutcome::NotCommitted;
                }
                if let Some(m) = next.ops.get_mut(&op_id) {
                    m.observation = OpObservation::FailedDefinitive;
                }
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
                next.rejected_stale_fences += 1;
                return next;
            }
            let seq = next.next_effect_seq;
            next.next_effect_seq += 1;
            let retain_until = next.epoch + bounds.evidence_retention_epochs;
            next.effects.push(AuthoritativeEffect {
                effect_seq: seq,
                op_id,
                actor: op.actor,
                subject: op.subject,
                scope: op.scope,
                committed_gen: op.expected_gen,
                payload_hash: op.payload_hash,
                evidence_retained_until: retain_until,
            });
            next.resource.evidence_retained_until =
                next.resource.evidence_retained_until.max(retain_until);
            if let Some(d) = next.dedupe.get_mut(&op_id) {
                d.outcome = DedupeOutcome::Committed(seq);
                d.expires_at_epoch = next.epoch + bounds.dedupe_ttl_epochs;
            }
            if let Some(m) = next.ops.get_mut(&op_id) {
                m.committed_seq = Some(seq);
                // Commit succeeded on server, but acknowledgement was lost in flight!
                m.observation = OpObservation::AckLost;
            }
            next.delayed_responses.push(DelayedResponse {
                op_id,
                actor: op.actor,
                effect_seq: seq,
                delivered_count: 0,
            });
            next.resource.has_uncertain_effect = next.has_any_unknown_op();
        }
        ModelAction::CrashAfterEffectBeforeReceipt { op_id } => {
            if !next.service_available {
                return next;
            }
            let Some(op) = next.ops.get(&op_id).cloned() else {
                return next;
            };
            if op.observation != OpObservation::NotYetObserved || op.committed_seq.is_some() {
                return next;
            }
            let fence_ok = matches!(
                next.lease_state,
                ModelLeaseState::Active { owner, generation, .. }
                    if owner == op.actor && generation == next.task_gen && op.expected_gen == generation
            );
            let stale_bypass = fault == FaultMode::StaleFenceBypass
                && matches!(next.lease_state, ModelLeaseState::Active { .. })
                && op.expected_gen < next.task_gen;
            if !(fence_ok || stale_bypass) {
                if let Some(d) = next.dedupe.get_mut(&op_id) {
                    d.outcome = DedupeOutcome::NotCommitted;
                }
                if let Some(m) = next.ops.get_mut(&op_id) {
                    m.observation = OpObservation::FailedDefinitive;
                }
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
                next.rejected_stale_fences += 1;
                return next;
            }
            // Authoritative effect committed, process died before updating dedupe receipt!
            let seq = next.next_effect_seq;
            next.next_effect_seq += 1;
            let retain_until = next.epoch + bounds.evidence_retention_epochs;
            next.effects.push(AuthoritativeEffect {
                effect_seq: seq,
                op_id,
                actor: op.actor,
                subject: op.subject,
                scope: op.scope,
                committed_gen: op.expected_gen,
                payload_hash: op.payload_hash,
                evidence_retained_until: retain_until,
            });
            next.resource.evidence_retained_until =
                next.resource.evidence_retained_until.max(retain_until);
            if let Some(m) = next.ops.get_mut(&op_id) {
                m.committed_seq = Some(seq);
                m.observation = OpObservation::UnknownAfterEffect;
            }
            // Dedupe stays UNKNOWN; resource keeps has_uncertain_effect = true until reconciled.
            next.resource.has_uncertain_effect = true;
            if fault == FaultMode::OverConservativeLivenessDeadlock {
                // BUG: latches an unrelated permanent uncertainty flag that reconciliation never clears
                next.unrelated_uncertainty_latch = true;
            }
        }
        ModelAction::DeliverDelayedOrDuplicateResponse { idx } => {
            if let Some(resp) = next.delayed_responses.get_mut(idx) {
                resp.delivered_count = resp.delivered_count.saturating_add(1);
                let op_id = resp.op_id;
                let seq = resp.effect_seq;
                if let Some(op) = next.ops.get_mut(&op_id)
                    && matches!(
                        op.observation,
                        OpObservation::AckLost | OpObservation::UnknownAfterEffect
                    )
                {
                    op.observation = OpObservation::Acknowledged(seq);
                    next.acknowledged_ops.insert(op_id, seq);
                }
                if let Some(d) = next.dedupe.get_mut(&op_id)
                    && d.outcome == DedupeOutcome::Unknown
                {
                    d.outcome = DedupeOutcome::Committed(seq);
                }
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
            }
        }
        ModelAction::ClientRetryMutation {
            actor,
            op_id,
            payload_hash,
            cached_gen,
        } => {
            if !next.service_available {
                return next;
            }
            let Some(op_snapshot) = next.ops.get(&op_id).cloned() else {
                return next;
            };
            if op_snapshot.retry_count >= bounds.max_retries {
                return next;
            }
            if let Some(op) = next.ops.get_mut(&op_id) {
                op.retry_count += 1;
            }

            if fault == FaultMode::BlindRetryAfterAckLoss
                && op_snapshot.observation == OpObservation::AckLost
            {
                // BUG: blindly executes mutation again after commit-before-ack loss
                // without checking dedupe / existing authoritative effects!
                let seq = next.next_effect_seq;
                next.next_effect_seq += 1;
                let retain_until = next.epoch + bounds.evidence_retention_epochs;
                next.effects.push(AuthoritativeEffect {
                    effect_seq: seq,
                    op_id,
                    actor,
                    subject: op_snapshot.subject,
                    scope: op_snapshot.scope,
                    committed_gen: cached_gen.max(next.task_gen),
                    payload_hash,
                    evidence_retained_until: retain_until,
                });
                if let Some(op) = next.ops.get_mut(&op_id) {
                    op.observation = OpObservation::Acknowledged(seq);
                }
                next.acknowledged_ops.insert(op_id, seq);
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
                return next;
            }

            // Clean protocol: first check dedupe table (exact binding: subject, scope, generation, payload)
            if let Some(existing) = next.dedupe.get(&op_id).cloned() {
                if existing.payload_hash != payload_hash
                    || existing.subject != op_snapshot.subject
                    || existing.scope != op_snapshot.scope
                    || existing.expected_gen != op_snapshot.expected_gen
                {
                    // BROKER_DEDUPE_PAYLOAD_MISMATCH: reject changed request, never reuse prior success
                    next.rejected_payload_mismatches += 1;
                    return next;
                }
                match existing.outcome {
                    DedupeOutcome::Committed(seq) => {
                        if let Some(op) = next.ops.get_mut(&op_id) {
                            op.observation = OpObservation::Acknowledged(seq);
                        }
                        next.acknowledged_ops.insert(op_id, seq);
                        next.resource.has_uncertain_effect = next.has_any_unknown_op();
                        return next;
                    }
                    DedupeOutcome::Unknown => {
                        // Persist uncertainty; do not re-execute until authoritative reconciliation!
                        return next;
                    }
                    DedupeOutcome::NotCommitted => {
                        return next;
                    }
                }
            }

            // Finite dedupe window expired: MUST reconcile against authoritative effect log
            // before admitting any re-execution (never assume infinite dedupe cache).
            if let Some(prior_eff) = next.effects.iter().find(|e| e.op_id == op_id).cloned() {
                if prior_eff.payload_hash != payload_hash
                    || prior_eff.committed_gen != op_snapshot.expected_gen
                {
                    next.rejected_payload_mismatches += 1;
                } else {
                    if let Some(op) = next.ops.get_mut(&op_id) {
                        op.observation = OpObservation::Acknowledged(prior_eff.effect_seq);
                    }
                    next.acknowledged_ops.insert(op_id, prior_eff.effect_seq);
                }
                next.resource.has_uncertain_effect = next.has_any_unknown_op();
                return next;
            }
            // Otherwise rejected unless current fence matches (no silent re-execution)
            if cached_gen != next.task_gen {
                next.rejected_stale_fences += 1;
            }
        }
        ModelAction::ReconcileUnknownEffect { op_id } => {
            if !next.service_available {
                return next;
            }
            // Authoritative readback resolves UNKNOWN/AckLost from committed effect log
            if let Some(eff) = next.effects.iter().find(|e| e.op_id == op_id).cloned() {
                if let Some(d) = next.dedupe.get_mut(&op_id) {
                    d.outcome = DedupeOutcome::Committed(eff.effect_seq);
                }
                if let Some(op) = next.ops.get_mut(&op_id) {
                    op.committed_seq = Some(eff.effect_seq);
                    op.observation = OpObservation::Acknowledged(eff.effect_seq);
                }
                next.acknowledged_ops.insert(op_id, eff.effect_seq);
            } else {
                if let Some(d) = next.dedupe.get_mut(&op_id) {
                    d.outcome = DedupeOutcome::NotCommitted;
                }
                if let Some(op) = next.ops.get_mut(&op_id) {
                    op.observation = OpObservation::FailedDefinitive;
                }
            }
            next.resource.has_uncertain_effect =
                next.has_any_unknown_op() || next.unrelated_uncertainty_latch;
        }
        ModelAction::ReadHistoricalReceipt { op_id, .. } => {
            if next.effects.iter().any(|e| e.op_id == op_id) {
                next.historical_readbacks += 1;
            }
        }
        ModelAction::CompleteAndRetireCustody { actor, cached_gen } => {
            if !next.service_available {
                return next;
            }
            if let ModelLeaseState::Active {
                owner, generation, ..
            } = next.lease_state
            {
                if owner == actor && cached_gen == generation && generation == next.task_gen {
                    next.lease_state = ModelLeaseState::Completed {
                        final_owner: actor,
                        generation,
                    };
                } else {
                    next.rejected_stale_fences += 1;
                }
            } else {
                next.rejected_stale_fences += 1;
            }
        }
        ModelAction::CollectorPlanCleanup { collector } => {
            // Even the buggy TOCTOU collector checks eligibility accurately at planning time;
            // the bug is failing to recheck at the later effect boundary after state changes!
            let eligible = next.is_reclaim_eligible_now();
            next.collector_plans[collector.index()] = Some(CleanupPlan {
                planned_task_gen: next.task_gen,
                planned_res_gen: next.resource.res_gen,
                planned_eligible: eligible,
            });
        }
        ModelAction::CollectorExecuteCleanup { collector } => {
            if !next.service_available {
                return next;
            }
            let Some(plan) = next.collector_plans[collector.index()].take() else {
                return next;
            };
            if !plan.planned_eligible || next.resource.reclaimed {
                return next;
            }
            if fault == FaultMode::ToctouPlanTimeGc {
                // BUG: executes removal based on stale planning-time eligibility without
                // rechecking generation, live custody, dependencies, or uncertain effects!
                next.resource.reclaimed = true;
                next.resource.reclaim_count += 1;
                return next;
            }
            // Clean protocol: recheck exact generation, resource identity, custody,
            // dependencies, uncertain effects, and retention at the effect boundary!
            let still_matches = plan.planned_task_gen == next.task_gen
                && plan.planned_res_gen == next.resource.res_gen
                && next.is_reclaim_eligible_now()
                && !next.unrelated_uncertainty_latch;
            if still_matches {
                next.resource.reclaimed = true;
                next.resource.reclaim_count += 1;
            }
        }
    }

    next
}

// ============================================================================
// 3. Independent Invariant Checker (All 5 #2174 Invariants)
// ============================================================================

fn check_safety_invariants(
    prev: &GovernanceModelState,
    action: ModelAction,
    next: &GovernanceModelState,
    trace: &[ModelAction],
) -> Option<Violation> {
    // Invariant 1: No acknowledged loss
    for (&op_id, &ack_seq) in &next.acknowledged_ops {
        let Some(eff) = next
            .effects
            .iter()
            .find(|e| e.op_id == op_id && e.effect_seq == ack_seq)
        else {
            return Some(Violation {
                invariant: InvariantKind::NoAcknowledgedLoss,
                detail: format!(
                    "acknowledged op_id={op_id} effect_seq={ack_seq} missing from authoritative effects"
                ),
                trace: trace.to_vec(),
            });
        };
        if next.resource.reclaimed && next.epoch < eff.evidence_retained_until {
            return Some(Violation {
                invariant: InvariantKind::NoAcknowledgedLoss,
                detail: format!(
                    "acknowledged op_id={op_id} evidence reclaimed at epoch={} before retained_until={}",
                    next.epoch, eff.evidence_retained_until
                ),
                trace: trace.to_vec(),
            });
        }
    }

    // Invariant 2: No duplicate effect
    let mut seen_ops = BTreeSet::new();
    for eff in &next.effects {
        if !seen_ops.insert(eff.op_id) {
            return Some(Violation {
                invariant: InvariantKind::NoDuplicateEffect,
                detail: format!(
                    "duplicate authoritative effect for logical op_id={} (total effects={})",
                    eff.op_id,
                    next.effects.len()
                ),
                trace: trace.to_vec(),
            });
        }
    }

    // Invariant 3: Fenced custody
    if next.effects.len() > prev.effects.len() {
        for newly_committed in &next.effects[prev.effects.len()..] {
            let valid_authority = matches!(
                prev.lease_state,
                ModelLeaseState::Active { owner, generation, .. }
                    if owner == newly_committed.actor
                        && generation == prev.task_gen
                        && newly_committed.committed_gen == prev.task_gen
            );
            if !valid_authority {
                return Some(Violation {
                    invariant: InvariantKind::FencedCustody,
                    detail: format!(
                        "stale/unauthorized mutation committed: actor={:?}, committed_gen={}, task_gen={}, lease={:?}, action={:?}",
                        newly_committed.actor,
                        newly_committed.committed_gen,
                        prev.task_gen,
                        prev.lease_state,
                        action
                    ),
                    trace: trace.to_vec(),
                });
            }
        }
    }
    if matches!(action, ModelAction::ReadHistoricalReceipt { .. })
        && (next.effects.len() != prev.effects.len()
            || next.lease_state != prev.lease_state
            || next.task_gen != prev.task_gen)
    {
        return Some(Violation {
            invariant: InvariantKind::FencedCustody,
            detail: "historical receipt readback mutated authoritative state".to_string(),
            trace: trace.to_vec(),
        });
    }

    // Invariant 4: Safe reclamation
    if next.resource.reclaim_count > 1 {
        return Some(Violation {
            invariant: InvariantKind::SafeReclamation,
            detail: format!(
                "resource reclaimed multiple times (reclaim_count={})",
                next.resource.reclaim_count
            ),
            trace: trace.to_vec(),
        });
    }
    if next.resource.reclaimed && !prev.resource.reclaimed {
        let safe = matches!(prev.lease_state, ModelLeaseState::Completed { .. })
            && !prev.resource.has_live_dependency
            && !prev.resource.has_uncertain_effect
            && !prev.has_any_unknown_op()
            && prev.epoch >= prev.resource.evidence_retained_until
            && prev.resource.clone_no_local_isolated;
        if !safe {
            return Some(Violation {
                invariant: InvariantKind::SafeReclamation,
                detail: format!(
                    "unsafe reclamation at effect boundary: lease={:?}, live_dep={}, uncertain={}, unknown_ops={}, epoch={}, retained_until={}",
                    prev.lease_state,
                    prev.resource.has_live_dependency,
                    prev.resource.has_uncertain_effect,
                    prev.has_any_unknown_op(),
                    prev.epoch,
                    prev.resource.evidence_retained_until
                ),
                trace: trace.to_vec(),
            });
        }
    }

    None
}

/// Invariant 5: Conditional liveness check.
/// Starting from any reachable state, once service recovers, live dependencies clear,
/// and bounded fair reconciliation/retirement steps execute, legitimate admitted work
/// must reconcile and eligible retired resources must make progress to reclamation.
fn check_conditional_liveness(
    state: &GovernanceModelState,
    fault: FaultMode,
    bounds: ExplorationBounds,
    trace: &[ModelAction],
) -> Option<Violation> {
    let mut s = state.clone();
    // Bounded fair recovery window: restore service, clear transient external dependency
    if !s.service_available {
        s = apply_action(&s, ModelAction::ServiceOutageToggle, fault, bounds);
    }
    if s.resource.has_live_dependency {
        s = apply_action(
            &s,
            ModelAction::SetResourceDependency { active: false },
            fault,
            bounds,
        );
    }

    // Drive bounded fair progress steps (max 16 steps)
    let liveness_bounds = ExplorationBounds {
        max_epoch: s.epoch + 8,
        ..bounds
    };
    for _ in 0..16 {
        // 1. Settle any in-flight NotYetObserved op
        if let Some(&op_id) = s
            .ops
            .iter()
            .find(|(_, op)| op.observation == OpObservation::NotYetObserved)
            .map(|(id, _)| id)
        {
            s = apply_action(
                &s,
                ModelAction::CommitMutationAndAck { op_id },
                fault,
                liveness_bounds,
            );
            continue;
        }
        // 2. Reconcile any unknown / ack-lost op
        if let Some(&op_id) = s
            .ops
            .iter()
            .find(|(_, op)| {
                matches!(
                    op.observation,
                    OpObservation::AckLost | OpObservation::UnknownAfterEffect
                )
            })
            .map(|(id, _)| id)
        {
            s = apply_action(
                &s,
                ModelAction::ReconcileUnknownEffect { op_id },
                fault,
                liveness_bounds,
            );
            continue;
        }
        // 3. Reclaim expired custody or complete active custody
        match s.lease_state {
            ModelLeaseState::Unclaimed => {
                s = apply_action(
                    &s,
                    ModelAction::ClientClaim {
                        actor: ClientId::ClientA,
                    },
                    fault,
                    liveness_bounds,
                );
                continue;
            }
            ModelLeaseState::Expired { .. } => {
                s = apply_action(
                    &s,
                    ModelAction::AuthorizedTakeoverOrRevoke {
                        new_owner: ClientId::ClientB,
                    },
                    fault,
                    liveness_bounds,
                );
                continue;
            }
            ModelLeaseState::Active {
                owner, generation, ..
            } => {
                s = apply_action(
                    &s,
                    ModelAction::CompleteAndRetireCustody {
                        actor: owner,
                        cached_gen: generation,
                    },
                    fault,
                    liveness_bounds,
                );
                continue;
            }
            ModelLeaseState::Completed { .. } => {}
        }
        // 4. Advance clock past evidence retention window
        if s.epoch < s.resource.evidence_retained_until {
            s = apply_action(&s, ModelAction::AdvanceClock, fault, liveness_bounds);
            continue;
        }
        // 5. Plan and execute eligible cleanup
        if !s.resource.reclaimed {
            s = apply_action(
                &s,
                ModelAction::CollectorPlanCleanup {
                    collector: CollectorId::CollectorA,
                },
                fault,
                liveness_bounds,
            );
            s = apply_action(
                &s,
                ModelAction::CollectorExecuteCleanup {
                    collector: CollectorId::CollectorA,
                },
                fault,
                liveness_bounds,
            );
        }
        break;
    }

    if s.has_any_unknown_op() || !s.resource.reclaimed {
        return Some(Violation {
            invariant: InvariantKind::ConditionalLiveness,
            detail: format!(
                "liveness stalled after recovery + bounded fair reconciliation: has_unknown={}, reclaimed={}, has_uncertain={}, latch={}",
                s.has_any_unknown_op(),
                s.resource.reclaimed,
                s.resource.has_uncertain_effect,
                s.unrelated_uncertainty_latch
            ),
            trace: trace.to_vec(),
        });
    }
    None
}

// ============================================================================
// 4. Bounded BFS Explorer, Seeded Adversarial Fuzzer & Exact Trace Replay
// ============================================================================

fn explore_bounded_bfs(fault: FaultMode, bounds: ExplorationBounds) -> ExplorationReport {
    let start = Instant::now();
    let initial = GovernanceModelState::initial();
    let mut visited: BTreeSet<GovernanceModelState> = BTreeSet::new();
    let mut queue: VecDeque<(GovernanceModelState, Vec<ModelAction>)> = VecDeque::new();
    let mut coverage: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut transitions_executed = 0usize;
    let mut liveness_checks_passed = 0usize;

    visited.insert(initial.clone());
    queue.push_back((initial, Vec::new()));

    while let Some((state, trace)) = queue.pop_front() {
        // Check conditional liveness on reachable states
        if let Some(v) = check_conditional_liveness(&state, fault, bounds, &trace) {
            return ExplorationReport {
                states_explored: visited.len(),
                transitions_executed,
                schedules_explored: 0,
                transition_coverage: coverage,
                liveness_checks_passed,
                violation: Some(v),
                elapsed_ms: start.elapsed().as_millis(),
            };
        }
        liveness_checks_passed += 1;

        if trace.len() >= bounds.max_depth {
            continue;
        }
        for action in enabled_actions(&state, bounds) {
            transitions_executed += 1;
            *coverage.entry(action.kind_name()).or_insert(0) += 1;
            let next = apply_action(&state, action, fault, bounds);
            let mut next_trace = trace.clone();
            next_trace.push(action);

            if let Some(v) = check_safety_invariants(&state, action, &next, &next_trace) {
                return ExplorationReport {
                    states_explored: visited.len(),
                    transitions_executed,
                    schedules_explored: 0,
                    transition_coverage: coverage,
                    liveness_checks_passed,
                    violation: Some(v),
                    elapsed_ms: start.elapsed().as_millis(),
                };
            }
            if visited.len() < bounds.max_states && visited.insert(next.clone()) {
                queue.push_back((next, next_trace));
            }
        }
    }

    ExplorationReport {
        states_explored: visited.len(),
        transitions_executed,
        schedules_explored: 0,
        transition_coverage: coverage,
        liveness_checks_passed,
        violation: None,
        elapsed_ms: start.elapsed().as_millis(),
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn choose(&mut self, len: usize) -> usize {
        (self.next_u64() as usize) % len
    }
}

fn explore_seeded_schedules(
    fault: FaultMode,
    bounds: ExplorationBounds,
    base_seed: u64,
    num_schedules: usize,
    steps_per_schedule: usize,
) -> ExplorationReport {
    let start = Instant::now();
    let mut distinct_states: BTreeSet<GovernanceModelState> = BTreeSet::new();
    let mut coverage: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut transitions_executed = 0usize;
    let mut liveness_checks_passed = 0usize;

    for sched_idx in 0..num_schedules {
        let mut rng = SplitMix64(base_seed.wrapping_add(sched_idx as u64));
        let mut state = GovernanceModelState::initial();
        let mut trace = Vec::with_capacity(steps_per_schedule);
        distinct_states.insert(state.clone());

        for _ in 0..steps_per_schedule {
            let candidates = enabled_actions(&state, bounds);
            if candidates.is_empty() {
                break;
            }
            let action = candidates[rng.choose(candidates.len())];
            transitions_executed += 1;
            *coverage.entry(action.kind_name()).or_insert(0) += 1;

            let next = apply_action(&state, action, fault, bounds);
            trace.push(action);

            if let Some(v) = check_safety_invariants(&state, action, &next, &trace) {
                return ExplorationReport {
                    states_explored: distinct_states.len(),
                    transitions_executed,
                    schedules_explored: sched_idx + 1,
                    transition_coverage: coverage,
                    liveness_checks_passed,
                    violation: Some(v),
                    elapsed_ms: start.elapsed().as_millis(),
                };
            }
            distinct_states.insert(next.clone());
            state = next;
        }

        if let Some(v) = check_conditional_liveness(&state, fault, bounds, &trace) {
            return ExplorationReport {
                states_explored: distinct_states.len(),
                transitions_executed,
                schedules_explored: sched_idx + 1,
                transition_coverage: coverage,
                liveness_checks_passed,
                violation: Some(v),
                elapsed_ms: start.elapsed().as_millis(),
            };
        }
        liveness_checks_passed += 1;
    }

    ExplorationReport {
        states_explored: distinct_states.len(),
        transitions_executed,
        schedules_explored: num_schedules,
        transition_coverage: coverage,
        liveness_checks_passed,
        violation: None,
        elapsed_ms: start.elapsed().as_millis(),
    }
}

fn replay_trace(
    fault: FaultMode,
    bounds: ExplorationBounds,
    trace: &[ModelAction],
) -> Option<Violation> {
    let mut state = GovernanceModelState::initial();
    let mut executed = Vec::with_capacity(trace.len());
    for &action in trace {
        let next = apply_action(&state, action, fault, bounds);
        executed.push(action);
        if let Some(v) = check_safety_invariants(&state, action, &next, &executed) {
            return Some(v);
        }
        state = next;
    }
    check_conditional_liveness(&state, fault, bounds, &executed)
}

// ============================================================================
// 5. State-Machine Verification & Negative Control Tests
// ============================================================================

#[test]
fn model_2174_clean_bounded_bfs_and_seeded_schedules_satisfy_all_five_invariants() {
    assert_eq!(
        MODEL_SOURCE_MAPPING.len(),
        18,
        "all 18 modeled transitions must map to exact accepted source symbols"
    );
    assert_eq!(
        GovernanceModelState::initial().op_observation(1),
        OpObservation::Absent
    );
    for entry in MODEL_SOURCE_MAPPING {
        assert!(
            !entry.abstraction_boundary.is_empty(),
            "abstraction boundary must be documented for {}",
            entry.transition
        );
    }

    let bfs_bounds = ExplorationBounds {
        max_depth: 7,
        max_states: 8_000,
        max_epoch: 5,
        max_ops: 2,
        lease_ttl_epochs: 1,
        dedupe_ttl_epochs: 2,
        evidence_retention_epochs: 1,
        max_retries: 2,
    };
    let bfs_report = explore_bounded_bfs(FaultMode::Clean, bfs_bounds);
    assert!(
        bfs_report.violation.is_none(),
        "clean model violated invariant under bounded BFS: {:?}",
        bfs_report.violation
    );
    assert!(
        bfs_report.states_explored >= 1_000,
        "bounded BFS must explore a nontrivial state graph (explored={})",
        bfs_report.states_explored
    );

    let fuzz_bounds = ExplorationBounds::default();
    let base_seed = 0x2174_0001u64;
    let fuzz_report = explore_seeded_schedules(FaultMode::Clean, fuzz_bounds, base_seed, 2_000, 28);
    assert!(
        fuzz_report.violation.is_none(),
        "clean model violated invariant under seeded schedules: {:?}",
        fuzz_report.violation
    );

    // Non-vacuous transition coverage: every one of the 18 modeled transitions MUST fire
    for entry in MODEL_SOURCE_MAPPING {
        let bfs_hits = bfs_report
            .transition_coverage
            .get(entry.transition)
            .copied()
            .unwrap_or(0);
        let fuzz_hits = fuzz_report
            .transition_coverage
            .get(entry.transition)
            .copied()
            .unwrap_or(0);
        assert!(
            bfs_hits + fuzz_hits > 0,
            "transition {} ({}) had zero coverage across BFS + seeded schedules",
            entry.transition,
            entry.production_symbol
        );
    }

    eprintln!(
        "=== #2174 Clean State-Machine Qualification ===\n\
         BFS: states={}, transitions={}, liveness_checks={}, elapsed={}ms\n\
         Seeded Fuzz (base_seed=0x{:x}, schedules={}, steps=28): distinct_states={}, transitions={}, liveness_checks={}, elapsed={}ms\n\
         Covered transitions: {}/{}",
        bfs_report.states_explored,
        bfs_report.transitions_executed,
        bfs_report.liveness_checks_passed,
        bfs_report.elapsed_ms,
        base_seed,
        fuzz_report.schedules_explored,
        fuzz_report.states_explored,
        fuzz_report.transitions_executed,
        fuzz_report.liveness_checks_passed,
        fuzz_report.elapsed_ms,
        MODEL_SOURCE_MAPPING.len(),
        MODEL_SOURCE_MAPPING.len()
    );
}

#[test]
fn model_2174_negative_controls_independently_catch_all_four_composed_races() {
    let bounds = ExplorationBounds {
        max_depth: 8,
        max_states: 12_000,
        max_epoch: 5,
        max_ops: 2,
        lease_ttl_epochs: 1,
        dedupe_ttl_epochs: 2,
        evidence_retention_epochs: 1,
        max_retries: 2,
    };

    let controls = [
        (
            "TOCTOU plan-time GC",
            FaultMode::ToctouPlanTimeGc,
            InvariantKind::SafeReclamation,
        ),
        (
            "Blind retry after ack-loss",
            FaultMode::BlindRetryAfterAckLoss,
            InvariantKind::NoDuplicateEffect,
        ),
        (
            "Stale fence bypass after takeover",
            FaultMode::StaleFenceBypass,
            InvariantKind::FencedCustody,
        ),
        (
            "Over-conservative liveness deadlock",
            FaultMode::OverConservativeLivenessDeadlock,
            InvariantKind::ConditionalLiveness,
        ),
    ];

    for (label, fault_mode, expected_invariant) in controls {
        let report = explore_bounded_bfs(fault_mode, bounds);
        let violation = report.violation.unwrap_or_else(|| {
            panic!("negative control '{label}' MUST fail with {expected_invariant:?}")
        });
        assert_eq!(
            violation.invariant, expected_invariant,
            "negative control '{label}' failed with unexpected invariant: {:?}",
            violation
        );
        assert!(
            !violation.trace.is_empty(),
            "negative control '{label}' must produce a non-empty replayable counterexample trace"
        );

        // Deterministically replay the minimal trace from initial state and confirm identical failure
        let replayed = replay_trace(fault_mode, bounds, &violation.trace)
            .expect("replaying minimal counterexample trace must reproduce failure");
        assert_eq!(replayed.invariant, expected_invariant);

        // Prove the clean model passes the EXACT SAME counterexample schedule safely!
        let clean_replay = replay_trace(FaultMode::Clean, bounds, &violation.trace);
        assert!(
            clean_replay.is_none(),
            "clean model must stay safe on negative control '{label}' trace {:?}, got {:?}",
            violation.trace,
            clean_replay
        );

        eprintln!(
            "Negative control [{label}]: caught {:?} ({}) in {} steps (states_explored={}, elapsed={}ms) -> trace={:?}",
            violation.invariant,
            violation.detail,
            violation.trace.len(),
            report.states_explored,
            report.elapsed_ms,
            violation.trace
        );
    }
}

// ============================================================================
// 6. Production-Linked Deterministic Rust/SQLite Regression Tests
// ============================================================================

fn decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(path) = Path::new(cargo_bin).canonicalize() {
        return path;
    }
    PathBuf::from(cargo_bin)
}

fn scrub_env(cmd: &mut Command, home: Option<&Path>, xdg: Option<[&Path; 4]>) {
    let keys: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            k.starts_with("DECAPOD_")
                || k.starts_with("GIT_")
                || k.starts_with("GITHUB_")
                || k.starts_with("BUILDKITE")
                || k.starts_with("CHANGE_")
                || k.starts_with("SOURCE_CI_")
                || k.starts_with("XDG_")
        })
        .collect();
    for k in keys {
        cmd.env_remove(k);
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(h) = home {
        cmd.env("HOME", h);
    }
    if let Some([cfg, data, state, cache]) = xdg {
        cmd.env("XDG_CONFIG_HOME", cfg)
            .env("XDG_DATA_HOME", data)
            .env("XDG_STATE_HOME", state)
            .env("XDG_CACHE_HOME", cache);
    }
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    scrub_env(&mut cmd, None, None);
    let out = cmd
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Concurrency Test",
            "-c",
            "user.email=concurrency-2174@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: stdout={} stderr={}",
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct ProdHarness {
    _temp: TempDir,
    repo: PathBuf,
    home: PathBuf,
    xdg: [PathBuf; 4],
}

impl ProdHarness {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let xdg = [
            temp.path().join("xdg_cfg"),
            temp.path().join("xdg_data"),
            temp.path().join("xdg_state"),
            temp.path().join("xdg_cache"),
        ];
        fs::create_dir_all(&home).unwrap();
        for d in &xdg {
            fs::create_dir_all(d).unwrap();
        }
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        fs::write(repo.join(".gitignore"), "/.decapod/data/\n").unwrap();
        fs::write(repo.join("README.md"), "concurrency 2174 fixture\n").unwrap();
        run_git(&repo, &["init", "--quiet", "--initial-branch=master"]);
        run_git(&repo, &["add", ".gitignore", "README.md"]);
        run_git(&repo, &["commit", "--quiet", "-m", "init"]);

        let h = Self {
            _temp: temp,
            repo,
            home,
            xdg,
        };
        let init = h.run_cli(
            &[
                "init",
                "--force",
                "--backend",
                "sqlite",
                "--no-ci",
                "--no-specs",
            ],
            &[],
        );
        assert!(
            init.status.success(),
            "decapod init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );
        h
    }

    fn run_cli(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(decapod_bin());
        scrub_env(
            &mut cmd,
            Some(&self.home),
            Some([
                self.xdg[0].as_path(),
                self.xdg[1].as_path(),
                self.xdg[2].as_path(),
                self.xdg[3].as_path(),
            ]),
        );
        cmd.current_dir(&self.repo)
            .args(args)
            .env("DECAPOD_VALIDATE_SKIP_GIT_GATES", "1");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("execute decapod")
    }

    fn acquire_session(&self, agent_id: &str) -> String {
        let out = self.run_cli(&["session", "acquire"], &[("DECAPOD_AGENT_ID", agent_id)]);
        assert!(
            out.status.success(),
            "session acquire failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("Password:"))
            .map(|p| p.trim().to_string())
            .expect("session acquire must emit Password")
    }
}

/// Production regression A (linked to BlindRetryAfterAckLoss & NoDuplicateEffect):
/// Exercises real `decapod` CLI + `group_broker` (`DECAPOD_GROUP_BROKER_REQUEST_ID`)
/// against real `.decapod/data/decapod.db` and `broker.dedupe.db`:
/// - First governed `todo add` commits exactly 1 task row and stores COMMITTED receipt.
/// - Same `request_id` + identical payload replay returns prior success with ZERO duplicate rows.
/// - Same `request_id` + altered payload fails closed (`BROKER_DEDUPE_PAYLOAD_MISMATCH`) with ZERO extra rows.
#[test]
fn prod_2174_ack_loss_same_request_id_dedupe_and_payload_mismatch_refusal() {
    let h = ProdHarness::new();
    let pw = h.acquire_session("agent-2174-dedupe");
    let req_id = "req_2174_ack_loss_idempotent_01";

    let env_common = [
        ("DECAPOD_AGENT_ID", "agent-2174-dedupe"),
        ("DECAPOD_SESSION_PASSWORD", pw.as_str()),
        ("DECAPOD_GROUP_BROKER_REQUEST_ID", req_id),
    ];

    // 1. First execution commits task
    let first = h.run_cli(
        &["todo", "add", "Idempotent Task Alpha", "--format", "json"],
        &env_common,
    );
    assert!(
        first.status.success(),
        "first todo add failed: stdout={} stderr={}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    let first_json: Value =
        serde_json::from_slice(&first.stdout).expect("first output should be json");
    let first_id = first_json["id"]
        .as_str()
        .expect("task id present")
        .to_string();

    // Independently read SQLite tasks table
    let db_path = todo_db_path(&h.repo.join(".decapod/data"));
    let conn = Connection::open(&db_path).expect("open real decapod.db");
    let count_after_first: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
        .expect("count tasks");
    assert_eq!(count_after_first, 1, "first add must insert exactly 1 task");

    // 2. Simulate client retry after commit-before-ack loss: identical request_id + identical payload
    let replay = h.run_cli(
        &["todo", "add", "Idempotent Task Alpha", "--format", "json"],
        &env_common,
    );
    assert!(
        replay.status.success(),
        "same-payload replay must succeed idempotently: stderr={}",
        String::from_utf8_lossy(&replay.stderr)
    );
    let replay_json: Value =
        serde_json::from_slice(&replay.stdout).expect("replay output should be json");
    assert_eq!(
        replay_json["id"].as_str(),
        Some(first_id.as_str()),
        "replayed response must return exact original committed task identity"
    );
    let count_after_replay: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
        .expect("count tasks after replay");
    assert_eq!(
        count_after_replay, 1,
        "same-ID replay must NEVER create a duplicate task effect in SQLite"
    );

    // 3. Same request_id with altered payload MUST be rejected (BROKER_DEDUPE_PAYLOAD_MISMATCH)
    let mismatch = h.run_cli(
        &["todo", "add", "Altered Payload Beta", "--format", "json"],
        &env_common,
    );
    assert!(
        !mismatch.status.success(),
        "changed payload under reused request_id must fail closed"
    );
    let combined_err = format!(
        "{}\n{}",
        String::from_utf8_lossy(&mismatch.stdout),
        String::from_utf8_lossy(&mismatch.stderr)
    );
    assert!(
        combined_err.contains("BROKER_DEDUPE_PAYLOAD_MISMATCH"),
        "expected BROKER_DEDUPE_PAYLOAD_MISMATCH, got: {combined_err}"
    );
    let count_after_mismatch: i64 = conn
        .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
        .expect("count tasks after mismatch");
    assert_eq!(
        count_after_mismatch, 1,
        "payload mismatch must NEVER mutate SQLite tasks table"
    );

    // Independently verify durable request_dedupe table inside decapod.db contains COMMITTED entry
    let dedupe_status: String = conn
        .query_row(
            "SELECT status FROM request_dedupe WHERE request_id = ?1",
            db::params![req_id],
            |r| r.get(0),
        )
        .expect("read request_dedupe status");
    assert_eq!(dedupe_status, "COMMITTED");
}

/// Production regression B (linked to StaleFenceBypass & FencedCustody):
/// Exercises real Decapod SQLite custody (`claim_task_with_lease`, authoritative expiry,
/// peer reclaim advancing `lease_generation`, stale `renew_claim_lease`, stale `update_status`,
/// and read-only historical receipt readback).
#[test]
fn prod_2174_takeover_fences_stale_generation_while_preserving_receipt_readback() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "--quiet", "--initial-branch=master"]);
    fs::write(repo.join("README.md"), "fencing 2174\n").unwrap();
    run_git(&repo, &["add", "README.md"]);
    run_git(&repo, &["commit", "--quiet", "-m", "init"]);

    let store_root = repo.join(".decapod/data");
    fs::create_dir_all(&store_root).unwrap();
    initialize_todo_db(&store_root).expect("init todo db");
    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.clone(),
    };

    // Create task via real SQLite table + claim API
    let conn = Connection::open(todo_db_path(&store_root)).expect("open todo db");
    let task_id = "code_01m90d2174fence1";
    conn.execute(
        "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
         VALUES(?1,'2174fn','Fenced Custody Task','open','1Z','1Z',?2,'root','',0)",
        db::params![task_id, repo.canonicalize().unwrap().to_string_lossy()],
    )
    .expect("seed task");

    // 1. agent-a claims exclusively with a 1-second TTL -> lease_generation = 1
    let claim_a = claim_task_with_lease(
        &store_root,
        task_id,
        "agent-a",
        ClaimMode::Exclusive,
        Some(1),
        None,
    )
    .expect("agent-a claim");
    assert_eq!(claim_a["status"], "ok");
    assert_eq!(claim_a["result"]["lease_generation"], 1);
    let rev_after_a = get_task(&store_root, task_id)
        .unwrap()
        .expect("task exists")
        .revision;

    // 2. Wait for real authoritative lease expiry -> agent-b reclaims -> lease_generation = 2
    std::thread::sleep(std::time::Duration::from_millis(1200));
    let claim_b = claim_task_with_lease(
        &store_root,
        task_id,
        "agent-b",
        ClaimMode::Exclusive,
        Some(600),
        None,
    )
    .expect("agent-b reclaim");
    assert_eq!(claim_b["status"], "ok");
    assert_eq!(claim_b["result"]["lease_generation"], 2);
    assert_eq!(claim_b["result"]["lease_lifecycle"], "reclaimed");

    // 3. Delayed stale agent-a attempts heartbeat renewal -> MUST be fenced with conflict!
    let stale_renew = renew_claim_lease(&store_root, task_id, "agent-a", Some(600))
        .expect("renew returns structured conflict envelope");
    assert_eq!(
        stale_renew["status"], "conflict",
        "stale agent-a heartbeat after takeover must be rejected with conflict, got: {stale_renew}"
    );
    assert_eq!(stale_renew["result"]["assigned_to"], "agent-b");

    // 4. Delayed stale agent-a attempts completion with stale revision -> MUST be rejected with conflict!
    let stale_done = update_status(
        &store,
        task_id,
        rev_after_a,
        "open",
        "done",
        "task.done",
        serde_json::json!({"actor": "agent-a"}),
    )
    .expect("update_status returns structured conflict envelope");
    assert_eq!(
        stale_done["status"], "conflict",
        "stale agent-a completion with superseded revision must be rejected with conflict, got: {stale_done}"
    );
    assert_eq!(stale_done["reason"], "stale_task_revision");

    // 5. Independently verify SQLite custody remained with agent-b at generation 2
    let (owner, lease_gen, status): (String, i64, String) = conn
        .query_row(
            "SELECT assigned_to, lease_generation, status FROM tasks WHERE id = ?1",
            db::params![task_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("read authoritative task custody");
    assert_eq!(owner, "agent-b");
    assert_eq!(lease_gen, 2);
    assert_eq!(status, "open");

    // 6. Historical receipt readback remains available without granting write permission
    let readback = get_task(&store_root, task_id)
        .expect("historical readback succeeds")
        .expect("task present");
    assert_eq!(readback.assigned_to, "agent-b");
    let event_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo'",
            [],
            |r| r.get(0),
        )
        .expect("count historical events");
    assert!(
        event_count >= 2,
        "authoritative audit events must remain readable (count={event_count})"
    );
}

/// Production regression C (linked to ToctouPlanTimeGc & SafeReclamation):
/// Exercises real Git repository + real `.decapod/data/decapod.db` + `OwnedWorkspace::verify`
/// + `workspace::prune_workspaces_report` + isolated `git clone --no-local`:
/// - Active claimed worktree is preserved.
/// - Completed dirty worktree with uncommitted work is preserved.
/// - Swapped-inode directory fails `OwnedWorkspace::verify()` at the effect boundary.
/// - Isolated `git clone --no-local` preserves its independent object database (no alternates).
/// - Clean merged worktree for completed retired task is safely reclaimed without harming
///   canonical repo or `.decapod/data/decapod.db`.
#[test]
fn prod_2174_toctou_reclamation_preserves_active_and_reclaims_retired_isolated_clone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let main_repo = tmp.path().join("main_repo");
    fs::create_dir_all(&main_repo).unwrap();
    run_git(&main_repo, &["init", "--quiet", "--initial-branch=master"]);
    fs::write(main_repo.join("README.md"), "reclamation 2174\n").unwrap();
    run_git(&main_repo, &["add", "README.md"]);
    run_git(&main_repo, &["commit", "--quiet", "-m", "initial"]);

    let store_root = main_repo.join(".decapod/data");
    fs::create_dir_all(&store_root).unwrap();
    initialize_todo_db(&store_root).expect("init todo db");
    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.clone(),
    };
    let conn = Connection::open(todo_db_path(&store_root)).expect("open decapod.db");
    let canonical_repo = main_repo.canonicalize().unwrap();

    // Seed two tasks: active_id (stays claimed) and done_id (completed + merged)
    let active_id = "code_01m90d2174actv01";
    let done_id = "code_01m90d2174done02";
    for (id, hash, title) in [
        (active_id, "actv01", "Active Workstream"),
        (done_id, "done02", "Retired Workstream"),
    ] {
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
             VALUES(?1,?2,?3,'open','1Z','1Z',?4,'root','agent-a',0)",
            db::params![id, hash, title, canonical_repo.to_string_lossy()],
        )
        .expect("seed task");
    }
    claim_task(&store_root, active_id, "agent-a", ClaimMode::Exclusive).expect("claim active");
    claim_task(&store_root, done_id, "agent-a", ClaimMode::Exclusive).expect("claim done");
    yield_claim_lease(&store_root, done_id, "agent-a", "retire custody").expect("yield done");
    let done_rev = get_task(&store_root, done_id).unwrap().unwrap().revision;
    update_status(
        &store,
        done_id,
        done_rev,
        "open",
        "done",
        "task.done",
        serde_json::json!({"actor": "agent-a"}),
    )
    .expect("complete done task");

    let ws_root = main_repo.join(".decapod/workspaces");
    fs::create_dir_all(&ws_root).unwrap();

    // Create linked worktrees for active and retired tasks
    let active_wt = ws_root.join("agent-a-todo-actv01-active");
    let done_wt = ws_root.join("agent-a-todo-done02-retired");
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/a/active",
            active_wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "agent/a/retired",
            done_wt.to_str().unwrap(),
            "HEAD",
        ],
    );

    // Verify isolated git clone --no-local retains an independent Git object store
    let isolated_clone = tmp.path().join("isolated-clone-no-local");
    run_git(
        tmp.path(),
        &[
            "clone",
            "--no-local",
            "--quiet",
            main_repo.to_str().unwrap(),
            isolated_clone.to_str().unwrap(),
        ],
    );
    assert!(
        !isolated_clone.join(".git/objects/info/alternates").exists(),
        "git clone --no-local must preserve independent Git object store without alternates"
    );

    // Verify OwnedWorkspace::verify() catches TOCTOU directory identity swap at effect boundary
    let owned_target = ws_root.join("agent-a-todo-toctou-swap");
    let owned = workspace_lifecycle::reserve(&main_repo, &owned_target, false)
        .expect("reserve owned workspace");
    assert!(
        owned.verify().is_ok(),
        "original directory identity verifies"
    );
    let moved_aside = ws_root.join("moved-aside-original");
    fs::rename(&owned_target, &moved_aside).expect("move original dir");
    fs::create_dir_all(&owned_target).expect("create attacker replacement dir at same path");
    assert!(
        owned.verify().is_err(),
        "OwnedWorkspace::verify must fail closed when directory inode changes before removal"
    );
    // Clean up test scratch dir manually
    let _ = fs::remove_dir_all(&owned_target);
    let _ = fs::remove_dir_all(&moved_aside);
    drop(owned);

    // Run real workspace::prune_workspaces_report (non-force)
    let report =
        workspace::prune_workspaces_report(&main_repo, false).expect("prune_workspaces_report");
    assert!(
        active_wt.exists(),
        "active claimed worktree must NEVER be reclaimed"
    );
    assert!(
        !done_wt.exists(),
        "clean merged worktree for completed task must be reclaimed (report={report:?})"
    );
    assert!(
        main_repo.join("README.md").is_file() && todo_db_path(&store_root).is_file(),
        "canonical repository and .decapod/data/decapod.db must remain intact"
    );
}

// ============================================================================
// #2126 Observation-Bound Conditional Mutation (CAS) Regressions
// ============================================================================

/// #2126 Regression A: Two concurrent clients observing the same task revision
/// attempt incompatible conditional edits -> exactly ONE accepted effect and
/// ONE typed `REVISION_CONFLICT` carrying `(resource_id, expected_revision, observed_revision)`;
/// non-conflicting task work proceeds cleanly; re-observation + retry succeeds;
/// conditional comments enforce the observed revision atomically.
#[test]
fn prod_2126_concurrent_conditional_todo_mutations_one_winner_one_revision_conflict() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    run_git(&repo, &["init", "--quiet", "--initial-branch=master"]);
    fs::write(repo.join("README.md"), "cas 2126\n").unwrap();
    run_git(&repo, &["add", "README.md"]);
    run_git(&repo, &["commit", "--quiet", "-m", "init"]);

    let store_root = repo.join(".decapod/data");
    fs::create_dir_all(&store_root).unwrap();
    initialize_todo_db(&store_root).expect("init todo db");

    let conn = Connection::open(todo_db_path(&store_root)).expect("open todo db");
    let task_a = "feat_01m90d2126casa01";
    let task_b = "feat_01m90d2126casb02";
    let canonical_repo = repo.canonicalize().unwrap().to_string_lossy().to_string();
    for (id, hash, title) in [
        (task_a, "2126a1", "Shared Resource Alpha"),
        (task_b, "2126b2", "Independent Resource Beta"),
    ] {
        conn.execute(
            "INSERT INTO tasks(id,hash,title,status,created_at,updated_at,dir_path,scope,owner,revision)
             VALUES(?1,?2,?3,'open','1Z','1Z',?4,'root','',0)",
            db::params![id, hash, title, canonical_repo],
        )
        .expect("seed task");
    }

    let observed_rev = get_task(&store_root, task_a)
        .unwrap()
        .expect("task_a exists")
        .revision;
    assert_eq!(observed_rev, 0);

    // 1. Two independent threads observe revision 0 and submit incompatible edits simultaneously.
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let root_1 = store_root.clone();
    let root_2 = store_root.clone();
    let b1 = barrier.clone();
    let b2 = barrier.clone();

    let t1 = std::thread::spawn(move || {
        b1.wait();
        edit_task_with_expected_revision(
            &root_1,
            task_a,
            Some("Client One Title"),
            None,
            None,
            None,
            Some(observed_rev),
        )
    });
    let t2 = std::thread::spawn(move || {
        b2.wait();
        edit_task_with_expected_revision(
            &root_2,
            task_a,
            Some("Client Two Title"),
            None,
            None,
            None,
            Some(observed_rev),
        )
    });

    let r1 = t1.join().expect("thread 1");
    let r2 = t2.join().expect("thread 2");

    let (ok_val, err_msg) = match (r1, r2) {
        (Ok(ok), Err(err)) | (Err(err), Ok(ok)) => (ok, err.to_string()),
        (Ok(a), Ok(b)) => panic!("both conflicting conditional edits succeeded: {a:?} and {b:?}"),
        (Err(a), Err(b)) => panic!("both conditional edits failed: {a} and {b}"),
    };

    assert_eq!(ok_val["status"], "ok");
    assert_eq!(ok_val["revision"], 1);
    assert!(
        err_msg.contains("REVISION_CONFLICT"),
        "loser must receive REVISION_CONFLICT, got: {err_msg}"
    );
    assert!(
        err_msg.contains(&format!("resource_id={task_a}"))
            && err_msg.contains("expected_revision=0")
            && err_msg.contains("observed_revision=1"),
        "error must carry (resource_id, expected_revision, observed_revision): {err_msg}"
    );

    // Independently verify authoritative SQLite state & event count (zero conflicting events).
    let (db_title, db_rev): (String, i64) = conn
        .query_row(
            "SELECT title, revision FROM tasks WHERE id = ?1",
            db::params![task_a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read task_a");
    assert_eq!(db_rev, 1);
    assert!(
        db_title == "Client One Title" || db_title == "Client Two Title",
        "unexpected winning title: {db_title}"
    );
    let edit_events: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_id = ?1 AND event_type = 'task.edit'",
            db::params![task_a],
            |r| r.get(0),
        )
        .expect("count edit events");
    assert_eq!(
        edit_events, 1,
        "conflicting loser must NEVER append a task.edit event"
    );

    // 2. Non-conflicting conditional mutation on task_b proceeds cleanly.
    let independent = edit_task_with_expected_revision(
        &store_root,
        task_b,
        Some("Independent Update"),
        None,
        None,
        None,
        Some(0),
    )
    .expect("non-conflicting conditional edit on task_b must succeed");
    assert_eq!(independent["status"], "ok");
    assert_eq!(independent["revision"], 1);

    // 3. Valid re-observation + retry on task_a succeeds cleanly.
    let refreshed = get_task(&store_root, task_a).unwrap().unwrap();
    assert_eq!(refreshed.revision, 1);
    let retried = edit_task_with_expected_revision(
        &store_root,
        task_a,
        Some("Reconciled Title Rev2"),
        None,
        None,
        None,
        Some(refreshed.revision),
    )
    .expect("re-observed conditional edit must succeed");
    assert_eq!(retried["status"], "ok");
    assert_eq!(retried["revision"], 2);

    // 4. Conditional comment rejects stale revision and accepts current revision.
    let stale_comment_err = comment_task_with_expected_revision(
        &store_root,
        task_a,
        "Stale comment against rev 1",
        Some(1),
    )
    .expect_err("stale conditional comment must fail closed");
    let stale_comment_msg = stale_comment_err.to_string();
    assert!(
        stale_comment_msg.contains("REVISION_CONFLICT")
            && stale_comment_msg.contains(&format!("resource_id={task_a}"))
            && stale_comment_msg.contains("expected_revision=1")
            && stale_comment_msg.contains("observed_revision=2"),
        "unexpected stale comment error: {stale_comment_msg}"
    );
    let comment_count_after_conflict: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE stream = 'todo' AND subject_id = ?1 AND event_type = 'task.comment'",
            db::params![task_a],
            |r| r.get(0),
        )
        .expect("count comment events");
    assert_eq!(
        comment_count_after_conflict, 0,
        "stale comment must not append an event"
    );

    let fresh_comment = comment_task_with_expected_revision(
        &store_root,
        task_a,
        "Fresh comment against rev 2",
        Some(2),
    )
    .expect("fresh conditional comment must succeed");
    assert_eq!(fresh_comment["status"], "ok");
    assert_eq!(fresh_comment["revision"], 2);
}

/// #2126 Regression B: Two concurrent clients observing the same active knowledge
/// entry attempt incompatible conditional supersessions (both merge_key +
/// expected_supersedes_id and explicit supersedes) -> exactly ONE accepted effect
/// and ONE typed `REVISION_CONFLICT`, prior history preserved, valid re-observation
/// + retry succeeds.
#[test]
fn prod_2126_conditional_knowledge_supersession_and_merge_key_cas() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store_root = tmp.path().join(".decapod/data");
    fs::create_dir_all(&store_root).unwrap();
    db::initialize_knowledge_db(&store_root).expect("init knowledge db");
    let store = Store {
        kind: StoreKind::Repo,
        root: store_root.clone(),
    };

    // Seed initial active knowledge under merge_key = "cas-policy"
    add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_CAS_V1",
            title: "CAS Policy v1",
            content: "Initial policy",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: Some("cas-policy"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .expect("seed K_CAS_V1");

    // 1. Concurrent conditional merge_key supersessions observing K_CAS_V1
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let s1 = store.clone();
    let s2 = store.clone();
    let b1 = barrier.clone();
    let b2 = barrier.clone();

    let t1 = std::thread::spawn(move || {
        b1.wait();
        add_scoped_knowledge_conditional(
            &s1,
            AddKnowledgeParams {
                id: "K_CAS_V2A",
                title: "CAS Policy v2A",
                content: "Client A correction",
                provenance: "file:README.md",
                claim_id: None,
                merge_key: Some("cas-policy"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "root",
            Some("K_CAS_V1"),
        )
    });
    let t2 = std::thread::spawn(move || {
        b2.wait();
        add_scoped_knowledge_conditional(
            &s2,
            AddKnowledgeParams {
                id: "K_CAS_V2B",
                title: "CAS Policy v2B",
                content: "Client B correction",
                provenance: "file:README.md",
                claim_id: None,
                merge_key: Some("cas-policy"),
                conflict_policy: KnowledgeConflictPolicy::Supersede,
                status: "active",
                ttl_policy: "persistent",
                expires_ts: None,
            },
            "root",
            Some("K_CAS_V1"),
        )
    });

    let (winner, loser_err) = match (t1.join().unwrap(), t2.join().unwrap()) {
        (Ok(w), Err(e)) | (Err(e), Ok(w)) => (w, e.to_string()),
        (Ok(a), Ok(b)) => {
            panic!("both conflicting conditional knowledge writes succeeded: {a:?} and {b:?}")
        }
        (Err(a), Err(b)) => panic!("both conditional knowledge writes failed: {a} and {b}"),
    };

    assert_eq!(winner.action, "superseded");
    assert_eq!(winner.superseded_ids, vec!["K_CAS_V1".to_string()]);
    assert!(
        loser_err.contains("REVISION_CONFLICT")
            && loser_err.contains("resource_id=cas-policy")
            && loser_err.contains("expected_revision=K_CAS_V1")
            && loser_err.contains(&format!("observed_revision={}", winner.id)),
        "expected typed REVISION_CONFLICT referencing winner {}, got: {loser_err}",
        winner.id
    );

    // Prior history preserved; loser entry never written
    assert_eq!(
        get_knowledge(&store, "K_CAS_V1").unwrap().unwrap().status,
        "superseded"
    );
    let loser_id = if winner.id == "K_CAS_V2A" {
        "K_CAS_V2B"
    } else {
        "K_CAS_V2A"
    };
    assert!(
        get_knowledge(&store, loser_id).unwrap().is_none(),
        "rejected conditional knowledge write must not persist row {loser_id}"
    );

    // 2. Valid re-observation + conditional retry against winning ID succeeds
    let v3 = add_scoped_knowledge_conditional(
        &store,
        AddKnowledgeParams {
            id: "K_CAS_V3",
            title: "CAS Policy v3",
            content: "Reconciled after re-observation",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: Some("cas-policy"),
            conflict_policy: KnowledgeConflictPolicy::Supersede,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
        Some(&winner.id),
    )
    .expect("re-observed conditional knowledge supersede must succeed");
    assert_eq!(v3.action, "superseded");
    assert_eq!(v3.superseded_ids, vec![winner.id.clone()]);

    // 3. Explicit --supersedes double-supersession fails closed with typed REVISION_CONFLICT
    add_scoped_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_EXP_1",
            title: "Explicit v1",
            content: "Original",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
    )
    .expect("seed K_EXP_1");
    supersede_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_EXP_2",
            title: "Explicit v2",
            content: "First correction",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
        "K_EXP_1",
    )
    .expect("first supersede succeeds");
    let double_err = supersede_knowledge(
        &store,
        AddKnowledgeParams {
            id: "K_EXP_3",
            title: "Explicit v3 stale",
            content: "Conflicting stale correction",
            provenance: "file:README.md",
            claim_id: None,
            merge_key: None,
            conflict_policy: KnowledgeConflictPolicy::Merge,
            status: "active",
            ttl_policy: "persistent",
            expires_ts: None,
        },
        "root",
        "K_EXP_1",
    )
    .expect_err("second supersede of already-superseded K_EXP_1 must fail closed")
    .to_string();
    assert!(
        double_err.contains("REVISION_CONFLICT")
            && double_err.contains("resource_id=K_EXP_1")
            && double_err.contains("expected_revision=K_EXP_1")
            && double_err.contains("observed_revision=K_EXP_2"),
        "expected REVISION_CONFLICT with observed_revision=K_EXP_2, got: {double_err}"
    );
    assert!(get_knowledge(&store, "K_EXP_3").unwrap().is_none());
}

/// #2126 Regression C: Real `decapod` binary CLI + RPC parity across conditional
/// `todo edit`, `todo comment`, `todo done`, `todo archive`, `todo.done` RPC,
/// `store.upsert` knowledge (`expected_supersedes_id`), `interop.drift.check`,
/// and lost-ack `DECAPOD_GROUP_BROKER_REQUEST_ID` idempotency vs changed-payload refusal.
#[test]
fn prod_2126_real_binary_cli_rpc_parity_and_ack_loss_conditional_cas() {
    let h = ProdHarness::new();
    let pw = h.acquire_session("agent-2126-parity");
    let base_env = [
        ("DECAPOD_AGENT_ID", "agent-2126-parity"),
        ("DECAPOD_SESSION_PASSWORD", pw.as_str()),
        ("DECAPOD_CLAIM_AUTORUN", "0"),
    ];

    // Establish constitutional awareness for RPC calls (including store.upsert)
    run_git(&h.repo, &["checkout", "-b", "feat/test-2126-cas"]);
    let project_check = h.run_cli(
        &["govern", "project-check"],
        &[
            ("DECAPOD_AGENT_ID", "agent-2126-parity"),
            ("DECAPOD_SESSION_PASSWORD", pw.as_str()),
            ("DECAPOD_CLAIM_AUTORUN", "0"),
            ("DECAPOD_VALIDATE_SKIP_TOOLING_GATES", "1"),
            ("DECAPOD_VALIDATE_TIMEOUT_SECONDS", "30"),
        ],
    );
    assert!(
        project_check.status.success(),
        "govern project-check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&project_check.stdout),
        String::from_utf8_lossy(&project_check.stderr)
    );
    let const_get = h.run_cli(
        &[
            "rpc",
            "--op",
            "constitution.get",
            "--params",
            r#"{"section":"core/KERNEL_ORIENTATION"}"#,
        ],
        &base_env,
    );
    assert!(
        const_get.status.success(),
        "constitution.get failed: {}",
        String::from_utf8_lossy(&const_get.stderr)
    );
    let ctx_resolve = h.run_cli(
        &["rpc", "--op", "context.resolve", "--params", "{}"],
        &base_env,
    );
    assert!(
        ctx_resolve.status.success(),
        "context.resolve failed: {}",
        String::from_utf8_lossy(&ctx_resolve.stderr)
    );
    let init_rpc = h.run_cli(&["rpc", "--op", "agent.init", "--params", "{}"], &base_env);
    assert!(
        init_rpc.status.success(),
        "agent.init failed: {}",
        String::from_utf8_lossy(&init_rpc.stderr)
    );

    // 1. Add task via CLI and verify initial revision = 0
    let add_out = h.run_cli(
        &["todo", "add", "CLI/RPC CAS Task", "--format", "json"],
        &base_env,
    );
    assert!(
        add_out.status.success(),
        "todo add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let add_json: Value = serde_json::from_slice(&add_out.stdout).expect("add json");
    let task_id = add_json["id"].as_str().expect("task id").to_string();

    let db_path = todo_db_path(&h.repo.join(".decapod/data"));
    let conn = Connection::open(&db_path).expect("open decapod.db");

    // 2. Conditional CLI edit with stable request_id -> commits revision 1
    let edit_req_id = "req_2126_cond_edit_01";
    let edit_env = [
        ("DECAPOD_AGENT_ID", "agent-2126-parity"),
        ("DECAPOD_SESSION_PASSWORD", pw.as_str()),
        ("DECAPOD_CLAIM_AUTORUN", "0"),
        ("DECAPOD_GROUP_BROKER_REQUEST_ID", edit_req_id),
    ];
    let edit_ok = h.run_cli(
        &[
            "todo",
            "edit",
            "--id",
            &task_id,
            "--title",
            "Updated Rev1",
            "--expected-revision",
            "0",
            "--format",
            "json",
        ],
        &edit_env,
    );
    assert!(
        edit_ok.status.success(),
        "conditional todo edit failed: stdout={} stderr={}",
        String::from_utf8_lossy(&edit_ok.stdout),
        String::from_utf8_lossy(&edit_ok.stderr)
    );
    let edit_json: Value = serde_json::from_slice(&edit_ok.stdout).expect("edit json");
    assert_eq!(edit_json["revision"], 1);

    // Lost-ack replay: same request_id + same payload -> idempotent replay, revision stays 1
    let edit_replay = h.run_cli(
        &[
            "todo",
            "edit",
            "--id",
            &task_id,
            "--title",
            "Updated Rev1",
            "--expected-revision",
            "0",
            "--format",
            "json",
        ],
        &edit_env,
    );
    assert!(
        edit_replay.status.success(),
        "lost-ack replay must succeed idempotently: stderr={}",
        String::from_utf8_lossy(&edit_replay.stderr)
    );
    let rev_after_replay: i64 = conn
        .query_row(
            "SELECT revision FROM tasks WHERE id = ?1",
            db::params![&task_id],
            |r| r.get(0),
        )
        .expect("read rev");
    assert_eq!(
        rev_after_replay, 1,
        "idempotent replay must not re-apply mutation or bump revision"
    );

    // Reused request_id + altered payload -> BROKER_DEDUPE_PAYLOAD_MISMATCH
    let edit_altered = h.run_cli(
        &[
            "todo",
            "edit",
            "--id",
            &task_id,
            "--title",
            "Tampered Payload",
            "--expected-revision",
            "0",
            "--format",
            "json",
        ],
        &edit_env,
    );
    assert!(!edit_altered.status.success());
    let altered_err = format!(
        "{}\n{}",
        String::from_utf8_lossy(&edit_altered.stdout),
        String::from_utf8_lossy(&edit_altered.stderr)
    );
    assert!(
        altered_err.contains("BROKER_DEDUPE_PAYLOAD_MISMATCH"),
        "expected BROKER_DEDUPE_PAYLOAD_MISMATCH, got: {altered_err}"
    );

    // 3. Stale CLI edit, comment, and done with --expected-revision 0 MUST fail closed
    let stale_edit = h.run_cli(
        &[
            "todo",
            "edit",
            "--id",
            &task_id,
            "--title",
            "Stale Overwrite",
            "--expected-revision",
            "0",
        ],
        &base_env,
    );
    assert!(!stale_edit.status.success());
    let stale_edit_err = String::from_utf8_lossy(&stale_edit.stderr);
    assert!(
        stale_edit_err.contains("REVISION_CONFLICT")
            && stale_edit_err.contains("expected_revision=0")
            && stale_edit_err.contains("observed_revision=1"),
        "expected REVISION_CONFLICT on stale edit, got: {stale_edit_err}"
    );

    let stale_done_cli = h.run_cli(
        &["todo", "done", &task_id, "--expected-revision", "0"],
        &base_env,
    );
    assert!(!stale_done_cli.status.success());
    let stale_done_err = String::from_utf8_lossy(&stale_done_cli.stderr);
    assert!(
        stale_done_err.contains("REVISION_CONFLICT")
            && stale_done_err.contains("expected_revision=0")
            && stale_done_err.contains("observed_revision=1"),
        "expected REVISION_CONFLICT on stale todo done, got: {stale_done_err}"
    );

    // 4. Stale RPC todo.done returns typed revision_conflict + structured details
    let stale_rpc_params = serde_json::json!({
        "id": task_id,
        "expected_revision": 0,
    })
    .to_string();
    let stale_rpc = h.run_cli(
        &["rpc", "--op", "todo.done", "--params", &stale_rpc_params],
        &base_env,
    );
    assert!(!stale_rpc.status.success());
    let stale_rpc_json: Value = serde_json::from_slice(&stale_rpc.stdout).expect("stale rpc json");
    assert_eq!(stale_rpc_json["success"], false);
    assert_eq!(stale_rpc_json["error"]["code"], "revision_conflict");
    assert_eq!(stale_rpc_json["error"]["details"]["resource_id"], task_id);
    assert_eq!(stale_rpc_json["error"]["details"]["expected_revision"], 0);
    assert_eq!(stale_rpc_json["error"]["details"]["observed_revision"], 1);
    assert_eq!(
        stale_rpc_json["error"]["details"]["failure_class"],
        "stale_state_reread_required"
    );
    assert_eq!(stale_rpc_json["error"]["details"]["retry_safe"], false);

    // Verify task is still open at revision 1 in SQLite
    let (status_before_ok, rev_before_ok): (String, i64) = conn
        .query_row(
            "SELECT status, revision FROM tasks WHERE id = ?1",
            db::params![&task_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read task");
    assert_eq!(status_before_ok, "open");
    assert_eq!(rev_before_ok, 1);

    // 5. Valid RPC todo.done with observed expected_revision = 1 succeeds cleanly
    let ok_rpc_params = serde_json::json!({
        "id": task_id,
        "expected_revision": 1,
    })
    .to_string();
    let ok_rpc = h.run_cli(
        &["rpc", "--op", "todo.done", "--params", &ok_rpc_params],
        &base_env,
    );
    assert!(
        ok_rpc.status.success(),
        "valid conditional RPC todo.done failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ok_rpc.stdout),
        String::from_utf8_lossy(&ok_rpc.stderr)
    );
    let ok_rpc_json: Value = serde_json::from_slice(&ok_rpc.stdout).expect("ok rpc json");
    assert_eq!(ok_rpc_json["success"], true);
    assert_eq!(ok_rpc_json["result"]["revision"], 2);

    // 6. Stale CLI comment fails closed; observed revision = 2 succeeds
    let stale_comment_cli = h.run_cli(
        &[
            "todo",
            "comment",
            "--id",
            &task_id,
            "--comment",
            "Stale comment against rev 1",
            "--expected-revision",
            "1",
        ],
        &base_env,
    );
    assert!(!stale_comment_cli.status.success());
    let stale_comment_cli_err = String::from_utf8_lossy(&stale_comment_cli.stderr);
    assert!(
        stale_comment_cli_err.contains("REVISION_CONFLICT")
            && stale_comment_cli_err.contains("expected_revision=1")
            && stale_comment_cli_err.contains("observed_revision=2"),
        "expected REVISION_CONFLICT on stale comment, got: {stale_comment_cli_err}"
    );

    let ok_comment_cli = h.run_cli(
        &[
            "todo",
            "comment",
            "--id",
            &task_id,
            "--comment",
            "Fresh comment against rev 2",
            "--expected-revision",
            "2",
        ],
        &base_env,
    );
    assert!(
        ok_comment_cli.status.success(),
        "valid conditional comment failed: {}",
        String::from_utf8_lossy(&ok_comment_cli.stderr)
    );

    // 7. CLI + RPC store.upsert knowledge parity with expected_supersedes_id
    let k_cli_init = h.run_cli(
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "K_CLI_CAS_1",
            "--title",
            "CLI Knowledge v1",
            "--text",
            "Initial CLI entry",
            "--provenance",
            "file:README.md",
            "--merge-key",
            "cli-cas-key",
            "--on-conflict",
            "supersede",
        ],
        &base_env,
    );
    assert!(
        k_cli_init.status.success(),
        "CLI knowledge add failed: {}",
        String::from_utf8_lossy(&k_cli_init.stderr)
    );
    let k_cli_ok = h.run_cli(
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "K_CLI_CAS_2",
            "--title",
            "CLI Knowledge v2",
            "--text",
            "Conditional CLI supersede",
            "--provenance",
            "file:README.md",
            "--merge-key",
            "cli-cas-key",
            "--on-conflict",
            "supersede",
            "--expected-supersedes-id",
            "K_CLI_CAS_1",
        ],
        &base_env,
    );
    assert!(
        k_cli_ok.status.success(),
        "CLI conditional knowledge add failed: {}",
        String::from_utf8_lossy(&k_cli_ok.stderr)
    );
    let k_cli_stale = h.run_cli(
        &[
            "data",
            "knowledge",
            "add",
            "--id",
            "K_CLI_CAS_3",
            "--title",
            "CLI Knowledge v3 stale",
            "--text",
            "Stale conditional CLI supersede",
            "--provenance",
            "file:README.md",
            "--merge-key",
            "cli-cas-key",
            "--on-conflict",
            "supersede",
            "--expected-supersedes-id",
            "K_CLI_CAS_1",
        ],
        &base_env,
    );
    assert!(!k_cli_stale.status.success());
    let k_cli_stale_err = String::from_utf8_lossy(&k_cli_stale.stderr);
    assert!(
        k_cli_stale_err.contains("REVISION_CONFLICT")
            && k_cli_stale_err.contains("resource_id=cli-cas-key")
            && k_cli_stale_err.contains("expected_revision=K_CLI_CAS_1")
            && k_cli_stale_err.contains("observed_revision=K_CLI_CAS_2"),
        "expected REVISION_CONFLICT on stale CLI knowledge add, got: {k_cli_stale_err}"
    );
    let k1_params = serde_json::json!({
        "entity": "knowledge",
        "payload": {
            "id": "K_RPC_CAS_1",
            "title": "RPC Knowledge v1",
            "text": "Initial observation",
            "provenance": "file:README.md",
            "merge_key": "rpc-cas-key",
            "on_conflict": "supersede"
        }
    })
    .to_string();
    let k1 = h.run_cli(
        &["rpc", "--op", "store.upsert", "--params", &k1_params],
        &base_env,
    );
    assert!(
        k1.status.success(),
        "k1 upsert failed: {}",
        String::from_utf8_lossy(&k1.stderr)
    );

    let k2_params = serde_json::json!({
        "entity": "knowledge",
        "payload": {
            "id": "K_RPC_CAS_2",
            "title": "RPC Knowledge v2",
            "text": "Conditional supersede of v1",
            "provenance": "file:README.md",
            "merge_key": "rpc-cas-key",
            "on_conflict": "supersede",
            "expected_supersedes_id": "K_RPC_CAS_1"
        }
    })
    .to_string();
    let k2 = h.run_cli(
        &["rpc", "--op", "store.upsert", "--params", &k2_params],
        &base_env,
    );
    assert!(
        k2.status.success(),
        "k2 conditional upsert failed: stdout={} stderr={}",
        String::from_utf8_lossy(&k2.stdout),
        String::from_utf8_lossy(&k2.stderr)
    );

    let k3_stale_params = serde_json::json!({
        "entity": "knowledge",
        "payload": {
            "id": "K_RPC_CAS_3",
            "title": "RPC Knowledge v3 stale",
            "text": "Stale supersede expecting v1",
            "provenance": "file:README.md",
            "merge_key": "rpc-cas-key",
            "on_conflict": "supersede",
            "expected_supersedes_id": "K_RPC_CAS_1"
        }
    })
    .to_string();
    let k3_stale = h.run_cli(
        &["rpc", "--op", "store.upsert", "--params", &k3_stale_params],
        &base_env,
    );
    assert!(!k3_stale.status.success());
    let k3_json: Value = serde_json::from_slice(&k3_stale.stdout).expect("k3 stale json");
    assert_eq!(k3_json["success"], false);
    assert_eq!(k3_json["error"]["code"], "revision_conflict");
    assert_eq!(k3_json["error"]["details"]["resource_id"], "rpc-cas-key");
    assert_eq!(
        k3_json["error"]["details"]["expected_revision"],
        "K_RPC_CAS_1"
    );
    assert_eq!(
        k3_json["error"]["details"]["observed_revision"],
        "K_RPC_CAS_2"
    );

    // 8. Verify interop.drift.check remains 100% clean
    let drift = h.run_cli(
        &["rpc", "--op", "interop.drift.check", "--params", "{}"],
        &base_env,
    );
    assert!(
        drift.status.success(),
        "interop.drift.check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&drift.stdout),
        String::from_utf8_lossy(&drift.stderr)
    );
    let drift_json: Value = serde_json::from_slice(&drift.stdout).expect("drift json");
    assert_eq!(drift_json["success"], true);
}

// ============================================================================
// 5. Anomaly Tear Pilot (#2382): Real-Implementation Exploration & Exact Replay
// ============================================================================

#[test]
fn tear_2382_positive_control_real_sqlite_custody_bounded_exploration() {
    use decapod::core::tear_pilot::{
        ALL_CUSTODY_INVARIANTS, TEAR_LICENSE, TEAR_PINNED_CLI_VERSION, TEAR_PINNED_COMMIT,
        TearAssuranceDisposition, TearExplorationConfig, TearRunBounds,
        compute_custody_model_digest, run_custody_exploration,
    };

    let mut cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0001);
    cfg.bounds = TearRunBounds {
        max_schedules: 60,
        max_steps_per_schedule: 14,
        max_shrink_trials: 64,
        time_budget_ms: 180_000,
    };

    let result = run_custody_exploration(&cfg);

    assert_eq!(
        result.disposition,
        TearAssuranceDisposition::BoundedExplorationNoCounterexample,
        "positive control against real Decapod Local SQLite custody must observe 0 counterexamples: {result:?}"
    );
    assert!(
        !result.is_exhaustive_proof,
        "bounded deterministic exploration MUST never claim exhaustive/universal proof"
    );
    assert!(
        !result.grants_validation_readiness,
        "Tear verification lane MUST never grant decapod validate or PR readiness"
    );
    assert!(result.counterexample.is_none());
    assert_eq!(result.provider_pinned_commit, TEAR_PINNED_COMMIT);
    assert_eq!(result.provider_version, TEAR_PINNED_CLI_VERSION);
    assert_eq!(result.boundary.license, TEAR_LICENSE);
    assert_eq!(result.model_digest, compute_custody_model_digest());
    assert_eq!(result.coverage.schedules_explored, 60);
    assert!(
        result.coverage.transitions_executed >= 400,
        "expected >= 400 real SQLite custody transitions across 60 schedules, got {}",
        result.coverage.transitions_executed
    );
    assert!(
        result.coverage.reached_states >= 15,
        "expected non-trivial reached persisted SQLite state diversity, got {}",
        result.coverage.reached_states
    );
    assert!(
        result.coverage.distinct_operation_kinds.len() >= 9,
        "expected >= 9 distinct custody/receipt operations exercised, got {:?}",
        result.coverage.distinct_operation_kinds
    );
    for inv in ALL_CUSTODY_INVARIANTS {
        assert!(
            result
                .coverage
                .distinct_invariants_checked
                .iter()
                .any(|x| x == inv),
            "missing invariant {inv} from checked list"
        );
    }
    assert!(result.coverage.evidence_bytes > 0);
    assert!(
        !result.boundary.real_exercised_operations.is_empty()
            && !result.boundary.reference_model_expectations.is_empty()
            && !result.boundary.external_stand_ins.is_empty(),
        "boundary must explicitly separate real exercised SQLite ops, reference expectations, and controlled stand-ins"
    );

    eprintln!(
        "[tear-2382 positive-control] schedules={} transitions={} reached_states={} op_kinds={} duration_ms={} evidence_bytes={}",
        result.coverage.schedules_explored,
        result.coverage.transitions_executed,
        result.coverage.reached_states,
        result.coverage.distinct_operation_kinds.len(),
        result.coverage.duration_ms,
        result.coverage.evidence_bytes
    );
}

#[test]
fn tear_2382_negative_control_stale_generation_bypass_minimized_and_replayed() {
    use decapod::core::tear_pilot::{
        INV_NO_STALE_GEN_MUTATION, TEAR_PILOT_TOKEN_PREFIX, TearAssuranceDisposition,
        TearExplorationConfig, TearFaultInjection, TearReplayToken, TearRunBounds,
        replay_from_token, run_custody_exploration,
    };

    let mut cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0002);
    cfg.fault_injection = TearFaultInjection::BypassStaleGenerationFence;
    cfg.bounds = TearRunBounds {
        max_schedules: 20,
        max_steps_per_schedule: 12,
        max_shrink_trials: 64,
        time_budget_ms: 120_000,
    };

    let result = run_custody_exploration(&cfg);
    assert_eq!(
        result.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    assert!(!result.is_exhaustive_proof);
    assert!(!result.grants_validation_readiness);

    let ce = result
        .counterexample
        .as_ref()
        .expect("counterexample must be populated");
    assert_eq!(ce.violated_invariant_id, INV_NO_STALE_GEN_MUTATION);
    assert!(
        ce.minimized_step_count <= ce.original_step_count,
        "minimized trace ({}) must be <= original failing trace ({})",
        ce.minimized_step_count,
        ce.original_step_count
    );
    assert!(
        ce.minimized_step_count <= 4,
        "expected delta-debugging minimizer to shrink stale-gen bypass to <= 4 ops, got {}: {:?}",
        ce.minimized_step_count,
        ce.minimized_operations
    );
    assert!(ce.reproduced_on_fresh_replay);
    assert!(ce.replay_token.token.starts_with(TEAR_PILOT_TOKEN_PREFIX));

    // Independently decode and replay the token in a brand-new isolated disposable SQLite store.
    let decoded = TearReplayToken::decode(&ce.replay_token.token).expect("decode replay token");
    assert_eq!(decoded.digest_sha256, ce.replay_token.digest_sha256);
    assert_eq!(decoded.minimized_operations, ce.minimized_operations);

    let replayed = replay_from_token(&ce.replay_token.token, &cfg.boundary)
        .expect("exact replay in fresh disposable store succeeds");
    assert_eq!(
        replayed.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    let replayed_ce = replayed
        .counterexample
        .as_ref()
        .expect("replayed counterexample present");
    assert_eq!(replayed_ce.violated_invariant_id, ce.violated_invariant_id);
    assert_eq!(replayed_ce.before_state, ce.before_state);
    assert_eq!(replayed_ce.after_state, ce.after_state);
}

#[test]
fn tear_2382_negative_control_duplicate_owner_and_dropped_unknown_receipt_replay() {
    use decapod::core::tear_pilot::{
        INV_SINGLE_CUSTODY_OWNER, INV_TRUTHFUL_UNKNOWN_OUTCOME, TearAssuranceDisposition,
        TearExplorationConfig, TearFaultInjection, TearRunBounds, replay_from_token,
        run_custody_exploration,
    };

    // 1. Duplicate primary custody owner fault -> caught, minimized, replayed.
    let mut dup_cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0003);
    dup_cfg.fault_injection = TearFaultInjection::AllowDuplicateCustodyOwner;
    dup_cfg.bounds = TearRunBounds {
        max_schedules: 10,
        max_steps_per_schedule: 10,
        max_shrink_trials: 64,
        time_budget_ms: 120_000,
    };
    let dup_res = run_custody_exploration(&dup_cfg);
    assert_eq!(
        dup_res.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    let dup_ce = dup_res.counterexample.as_ref().expect("dup counterexample");
    assert_eq!(dup_ce.violated_invariant_id, INV_SINGLE_CUSTODY_OWNER);
    assert!(dup_ce.minimized_step_count <= 2);
    assert!(dup_ce.reproduced_on_fresh_replay);
    let dup_replay =
        replay_from_token(&dup_ce.replay_token.token, &dup_cfg.boundary).expect("replay dup");
    assert_eq!(
        dup_replay.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );

    // 2. Dropped UNKNOWN receipt on crash -> caught, minimized, replayed.
    let mut crash_cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0004);
    crash_cfg.fault_injection = TearFaultInjection::DropUnknownReceiptOnCrash;
    crash_cfg.bounds = TearRunBounds {
        max_schedules: 10,
        max_steps_per_schedule: 10,
        max_shrink_trials: 64,
        time_budget_ms: 120_000,
    };
    let crash_res = run_custody_exploration(&crash_cfg);
    assert_eq!(
        crash_res.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    let crash_ce = crash_res
        .counterexample
        .as_ref()
        .expect("crash counterexample");
    assert_eq!(crash_ce.violated_invariant_id, INV_TRUTHFUL_UNKNOWN_OUTCOME);
    assert!(crash_ce.minimized_step_count <= 3);
    assert!(crash_ce.reproduced_on_fresh_replay);
    let crash_replay =
        replay_from_token(&crash_ce.replay_token.token, &crash_cfg.boundary).expect("replay crash");
    assert_eq!(
        crash_replay.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
}

#[test]
fn tear_2382_adverse_fail_closed_controls_and_staleness() {
    use decapod::core::tear_pilot::{
        TearAssuranceDisposition, TearDeterminismBoundary, TearExplorationConfig, TearReplayToken,
        TearRunBounds, discover_tear_capability, evaluate_result_freshness, parse_tear_cli_output,
        replay_from_token, run_custody_exploration,
    };

    let clean_boundary = TearDeterminismBoundary::decapod_local_custody_pilot();

    // 1. Empty stdout NEVER infers success -> InconclusiveOrUnsupported.
    let (disp, reasons) = parse_tear_cli_output(Some(0), false, "", "", &clean_boundary);
    assert_eq!(disp, TearAssuranceDisposition::InconclusiveOrUnsupported);
    assert!(reasons.iter().any(|r| r.contains("TEAR_EMPTY_OUTPUT")));

    // 2. Timed-out exploration -> InconclusiveOrUnsupported.
    let (disp, reasons) = parse_tear_cli_output(
        Some(0),
        true,
        r#"{"verdict":"pass","runs":50}"#,
        "",
        &clean_boundary,
    );
    assert_eq!(disp, TearAssuranceDisposition::InconclusiveOrUnsupported);
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("TEAR_EXPLORATION_TIMED_OUT"))
    );

    // 3. Exit 0 with zero trials / unverified model -> InconclusiveOrUnsupported.
    let (disp, reasons) = parse_tear_cli_output(
        Some(0),
        false,
        r#"{"verdict":"pass","runs":0}"#,
        "",
        &clean_boundary,
    );
    assert_eq!(disp, TearAssuranceDisposition::InconclusiveOrUnsupported);
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("TEAR_UNVERIFIED_OR_ZERO_TRIALS"))
    );

    // 4. Upstream exit 2 (unknown/BOUNDED) -> InconclusiveOrUnsupported; exit 3 -> InfrastructureOrUsageFailure.
    let (disp2, _) = parse_tear_cli_output(
        Some(2),
        false,
        r#"{"verdict":"unknown"}"#,
        "",
        &clean_boundary,
    );
    assert_eq!(disp2, TearAssuranceDisposition::InconclusiveOrUnsupported);
    let (disp3, _) = parse_tear_cli_output(Some(3), false, "", "bad flag", &clean_boundary);
    assert_eq!(
        disp3,
        TearAssuranceDisposition::InfrastructureOrUsageFailure
    );

    // 5. Upstream exit 0 with runs > 0 -> BoundedExplorationNoCounterexample; exit 1 with counterexample -> CounterexampleObserved.
    let (disp0, _) = parse_tear_cli_output(
        Some(0),
        false,
        r#"{"verdict":"pass","runs":50}"#,
        "",
        &clean_boundary,
    );
    assert_eq!(
        disp0,
        TearAssuranceDisposition::BoundedExplorationNoCounterexample
    );
    let (disp1, _) = parse_tear_cli_output(
        Some(1),
        false,
        r#"{"verdict":"fail","replay_token":"tpbt1_demo"}"#,
        "",
        &clean_boundary,
    );
    assert_eq!(disp1, TearAssuranceDisposition::CounterexampleObserved);

    // 6. Uncontrolled external effect -> MUST refuse exact-replay claims everywhere.
    let mut leaky_boundary = clean_boundary.clone();
    leaky_boundary
        .uncontrolled_external_effects
        .push("live_hosted_cloud_http_egress".to_string());
    let (disp_leaky, reasons_leaky) = parse_tear_cli_output(
        Some(0),
        false,
        r#"{"verdict":"pass","runs":50}"#,
        "",
        &leaky_boundary,
    );
    assert_eq!(
        disp_leaky,
        TearAssuranceDisposition::InconclusiveOrUnsupported
    );
    assert!(
        reasons_leaky
            .iter()
            .any(|r| r.contains("UNCONTROLLED_EXTERNAL_EFFECTS_PRESENT"))
    );

    let mut leaky_cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0005);
    leaky_cfg.boundary = leaky_boundary.clone();
    let leaky_run = run_custody_exploration(&leaky_cfg);
    assert_eq!(
        leaky_run.disposition,
        TearAssuranceDisposition::InconclusiveOrUnsupported
    );
    assert!(
        leaky_run
            .rejection_reasons
            .iter()
            .any(|r| r.contains("UNCONTROLLED_EXTERNAL_EFFECTS_PRESENT"))
    );

    // 7. Stale / changed candidate SHA, model digest, seed, or scheduler -> StaleOrInapplicable.
    let mut fresh_cfg = TearExplorationConfig::canonical_custody_pilot("8fd6a0de1", 2382_0006);
    fresh_cfg.bounds = TearRunBounds {
        max_schedules: 2,
        max_steps_per_schedule: 8,
        max_shrink_trials: 16,
        time_budget_ms: 120_000,
    };
    let fresh_res = run_custody_exploration(&fresh_cfg);
    assert_eq!(
        fresh_res.disposition,
        TearAssuranceDisposition::BoundedExplorationNoCounterexample
    );

    let (same_disp, _) = evaluate_result_freshness(
        &fresh_res,
        &fresh_cfg.candidate_sha,
        &fresh_cfg.model_digest,
        fresh_cfg.seed,
        &fresh_cfg.scheduler,
    );
    assert_eq!(
        same_disp,
        TearAssuranceDisposition::BoundedExplorationNoCounterexample
    );

    for (cand, model, seed, sched, expected_code) in [
        (
            "deadbeef0",
            fresh_cfg.model_digest.as_str(),
            fresh_cfg.seed,
            fresh_cfg.scheduler.as_str(),
            "CANDIDATE_SHA_DRIFT",
        ),
        (
            fresh_cfg.candidate_sha.as_str(),
            "drifted-model-digest",
            fresh_cfg.seed,
            fresh_cfg.scheduler.as_str(),
            "MODEL_DIGEST_DRIFT",
        ),
        (
            fresh_cfg.candidate_sha.as_str(),
            fresh_cfg.model_digest.as_str(),
            fresh_cfg.seed + 1,
            fresh_cfg.scheduler.as_str(),
            "SEED_DRIFT",
        ),
        (
            fresh_cfg.candidate_sha.as_str(),
            fresh_cfg.model_digest.as_str(),
            fresh_cfg.seed,
            "different-scheduler-v2",
            "SCHEDULER_DRIFT",
        ),
    ] {
        let (stale_disp, drift) = evaluate_result_freshness(&fresh_res, cand, model, seed, sched);
        assert_eq!(stale_disp, TearAssuranceDisposition::StaleOrInapplicable);
        assert!(
            drift.iter().any(|d| d.contains(expected_code)),
            "expected {expected_code}, got {drift:?}"
        );
    }

    // 8. Missing pinned `tear` CLI binary fails closed as InfrastructureOrUsageFailure.
    let missing_bin = discover_tear_capability(Some(Path::new("/nonexistent/pinned/tear")));
    assert!(!missing_bin.available);
    assert_eq!(
        missing_bin.disposition,
        TearAssuranceDisposition::InfrastructureOrUsageFailure
    );

    // 9. Corrupted replay token fails closed; replay under leaky boundary refuses exact-replay claim.
    assert!(TearReplayToken::decode("tpbt1_decapod_00.deadbeefdeadbeef").is_err());
    let valid_token = TearReplayToken::build(&fresh_cfg, vec![0], vec![]).expect("build token");
    let leaky_replay = replay_from_token(&valid_token.token, &leaky_boundary)
        .expect("leaky replay returns result");
    assert_eq!(
        leaky_replay.disposition,
        TearAssuranceDisposition::InconclusiveOrUnsupported
    );
}

#[test]
fn tear_2382_composed_seam_fenced_passes_and_buggy_fixture_exposes_seam_failure_with_replay() {
    use decapod::core::tear_pilot::{
        ComposedSeamConfig, INV_SEAM_RECEIPT_GENERATION_BOUND, SeamReplayToken,
        TEAR_COMPOSED_SEAM_SCHEMA, TEAR_SEAM_TOKEN_PREFIX, TearAssuranceDisposition,
        TearAssuranceMethodKind, TearDeterminismBoundary, TearRunBounds, TearSeamImplementation,
        replay_composed_seam_token, run_composed_seam_exploration,
    };

    // 1. Real fenced seam passes standalone Component A, Component B, and composed seam checks
    //    within declared bounded exploration limits, while refusing universal proof/readiness claims.
    let mut fenced_cfg = ComposedSeamConfig::canonical(
        "584888b5c-tear-seam-2382",
        0x2382_c0a5_e101,
        TearSeamImplementation::FencedDecapodSeam,
    );
    fenced_cfg.bounds = TearRunBounds {
        max_schedules: 8,
        max_steps_per_schedule: 10,
        max_shrink_trials: 32,
        time_budget_ms: 60_000,
    };
    let fenced_res = run_composed_seam_exploration(&fenced_cfg);
    assert_eq!(fenced_res.schema, TEAR_COMPOSED_SEAM_SCHEMA);
    assert_eq!(
        fenced_res.disposition,
        TearAssuranceDisposition::BoundedExplorationNoCounterexample
    );
    assert_eq!(
        fenced_res.assurance_kind,
        TearAssuranceMethodKind::BoundedExploration
    );
    assert!(!fenced_res.asserts_universal_production_correctness);
    assert!(!fenced_res.grants_validation_readiness);
    assert!(fenced_res.component_a_all_passed);
    assert!(fenced_res.component_b_all_passed);
    assert!(fenced_res.seam_all_passed);
    assert!(fenced_res.counterexample.is_none());
    assert_eq!(fenced_res.schedules_explored, 8);
    assert!(fenced_res.transitions_executed >= 40);
    assert!(fenced_res.reached_states >= 3);

    // Verify explicit composed specification metadata & 4-way method taxonomy (#2400 / #2382).
    let spec = &fenced_res.specification;
    assert!(!spec.state_domain.is_empty());
    assert!(!spec.transition_domain.is_empty());
    assert!(!spec.preconditions.is_empty());
    assert!(!spec.postconditions.is_empty());
    assert!(!spec.component_a_invariants.is_empty());
    assert!(!spec.component_b_invariants.is_empty());
    assert!(
        spec.seam_invariants
            .iter()
            .any(|s| s.contains(INV_SEAM_RECEIPT_GENERATION_BOUND))
    );
    assert!(!spec.liveness_fairness_assumptions.is_empty());
    assert!(!spec.exercised_implementation_scope.is_empty());
    assert!(!spec.refusal_semantics.is_empty());
    assert_eq!(
        spec.assurance_taxonomy.active_method,
        TearAssuranceMethodKind::BoundedExploration
    );
    assert!(
        !spec
            .assurance_taxonomy
            .exhaustive_finite_model_definition
            .is_empty()
    );
    assert!(
        !spec
            .assurance_taxonomy
            .bounded_exploration_definition
            .is_empty()
    );
    assert!(!spec.assurance_taxonomy.sampled_check_definition.is_empty());
    assert!(!spec.assurance_taxonomy.theorem_proof_definition.is_empty());
    assert!(
        !spec
            .assurance_taxonomy
            .asserts_universal_production_correctness
    );
    assert!(!spec.assurance_taxonomy.grants_validation_readiness);

    // 2. Deliberately incorrect synthetic seam fixture:
    //    BOTH Component A (SQLite custody) AND Component B (SQLite request_dedupe) pass every
    //    standalone check, while the composed seam obligation fails, shrinks to the minimal
    //    counterexample, and deterministically reproduces on fresh replay.
    let buggy_cfg = ComposedSeamConfig::canonical(
        "584888b5c-tear-seam-2382",
        0x2382_c0a5_e101,
        TearSeamImplementation::BuggyUnfencedReceiptReplay,
    );
    let buggy_res = run_composed_seam_exploration(&buggy_cfg);
    assert_eq!(
        buggy_res.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    assert!(!buggy_res.asserts_universal_production_correctness);
    assert!(!buggy_res.grants_validation_readiness);
    assert!(buggy_res.component_a_all_passed);
    assert!(buggy_res.component_b_all_passed);
    assert!(!buggy_res.seam_all_passed);

    let cx = buggy_res
        .counterexample
        .as_ref()
        .expect("buggy synthetic seam must emit a minimal counterexample");
    assert_eq!(cx.violated_invariant_id, INV_SEAM_RECEIPT_GENERATION_BOUND);
    assert!(
        cx.component_a_standalone_passed,
        "Component A standalone check must pass"
    );
    assert!(
        cx.component_b_standalone_passed,
        "Component B standalone check must pass"
    );
    assert!(
        !cx.seam_obligation_passed,
        "Composed seam obligation must fail"
    );
    assert!(
        cx.minimized_step_count <= cx.original_step_count,
        "Minimizer must not grow counterexample"
    );
    assert!(
        cx.minimized_step_count <= 5,
        "Expected minimal seam counterexample <= 5 steps, got {}",
        cx.minimized_step_count
    );
    assert_ne!(cx.receipt_issued_actor, cx.active_custody_owner);
    assert!(cx.active_custody_generation > cx.receipt_issued_generation);
    assert!(cx.replay_token.token.starts_with(TEAR_SEAM_TOKEN_PREFIX));
    assert!(cx.reproduced_on_fresh_replay);

    // Independent fresh replay from token reproduces the exact seam violation.
    let replayed = replay_composed_seam_token(&cx.replay_token.token, &buggy_cfg.boundary)
        .expect("fresh seam replay must succeed");
    assert_eq!(
        replayed.disposition,
        TearAssuranceDisposition::CounterexampleObserved
    );
    assert!(replayed.component_a_all_passed);
    assert!(replayed.component_b_all_passed);
    assert!(!replayed.seam_all_passed);
    let replayed_cx = replayed.counterexample.expect("replayed counterexample");
    assert_eq!(
        replayed_cx.violated_invariant_id,
        INV_SEAM_RECEIPT_GENERATION_BOUND
    );
    assert!(replayed_cx.component_a_standalone_passed);
    assert!(replayed_cx.component_b_standalone_passed);
    assert!(!replayed_cx.seam_obligation_passed);

    // 3. Adverse fail-closed controls: zero bounds, leaky boundary, and tampered token refuse.
    let mut zero_cfg = fenced_cfg.clone();
    zero_cfg.bounds.max_schedules = 0;
    let zero_res = run_composed_seam_exploration(&zero_cfg);
    assert_eq!(
        zero_res.disposition,
        TearAssuranceDisposition::InconclusiveOrUnsupported
    );
    assert!(
        zero_res
            .rejection_reasons
            .iter()
            .any(|r| r.contains("TEAR_SEAM_ZERO_BOUNDS"))
    );

    let mut leaky_boundary = TearDeterminismBoundary::decapod_local_custody_pilot();
    leaky_boundary
        .uncontrolled_external_effects
        .push("uncontrolled_host_network_socket".to_string());
    let mut leaky_cfg = fenced_cfg;
    leaky_cfg.boundary = leaky_boundary.clone();
    let leaky_res = run_composed_seam_exploration(&leaky_cfg);
    assert_eq!(
        leaky_res.disposition,
        TearAssuranceDisposition::InconclusiveOrUnsupported
    );
    assert!(replay_composed_seam_token(&cx.replay_token.token, &leaky_boundary).is_err());
    assert!(SeamReplayToken::decode("tpbt1_decapod_seam_00.deadbeefdeadbeef").is_err());
}
