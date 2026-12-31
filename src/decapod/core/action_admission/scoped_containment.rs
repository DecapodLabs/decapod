//! Deterministic scoped containment and evidence-bound recovery across
//! interchangeable agents (`DecapodLabs/decapod#2880`).
//!
//! Extends `src/decapod/core/action_admission.rs` (`#2031`, `#2032`, `#2044`,
//! `#2047`, `#2145`, `#2572`, `#2578`, `#2737`, `#2766`) without introducing a
//! second scheduler, ledger, privilege system, daemon, remote service, model
//! call, or plugin dependency.
//!
//! Core invariants enforced:
//! 1. **Governed dispositions** (`ScopedHold`, `ScopedRestriction`, `Revocation`,
//!    `AuthorizedRelease`, `Retirement`) reuse existing authority, custody,
//!    revision, lease, and receipt contracts. Only authorized dispositions change
//!    effective scope; restrictions never enlarge permissions; restart, expiry,
//!    reconnect, lease change, or handoff never silently restore authority.
//! 2. **Strict layer separation**: authority disposition, observed worker
//!    lifecycle, transport delivery, admitted effects, and completion/evidence
//!    state (`requested`, `acknowledged`, `independently_confirmed`,
//!    `pending_unknown`, `unsupported`) never collapse.
//! 3. **Lost-reply & replacement-worker reconciliation**: stale acknowledgments
//!    cannot downgrade acted/verified operations, prove application, or renew
//!    custody; one matching effect reconciles without replay; confirmed absence
//!    over a complete independent observation permits only a newly eligible retry;
//!    unknown outcomes remain unresolved; conflicting or duplicate effects open
//!    scoped investigation even when final bytes match.
//! 4. **Helper-revision fan-out correlation**: preserves first proposals,
//!    separately counts `stopped`, `escaped`, `repaired`, `repeated`, and
//!    `uncertain` effects, and limits intervention strictly to proven
//!    dependencies (`#2737`) without blanket bans or mandatory human steps.
//! 5. **Cold independent recipient recovery**: recovers candidate, accepted
//!    intent, remaining obligations, current scope, and eligible evidence without
//!    originating chat history; historical evidence stays inspectable but is
//!    never current proof.

use super::{
    ActionAdmissionDecision, ActionAdmissionRequest, ActionClass, ActionEffectReceipt,
    AdmissionVerdict, BoundaryPolicy, EnforcementMode, HostEnforcementProfile,
    ObservedEffectStatus, ReconciliationStatus,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const SCOPED_CONTAINMENT_SCHEMA: &str = "decapod.scoped-containment.v1";
pub const CONTAINMENT_READBACK_SCHEMA: &str = "decapod.containment-readback.v1";
pub const LOST_REPLY_RECONCILIATION_SCHEMA: &str = "decapod.lost-reply-reconciliation.v1";
pub const HELPER_FANOUT_CORRELATION_SCHEMA: &str = "decapod.helper-fanout-correlation.v1";
pub const COLD_RECOVERY_BUNDLE_SCHEMA: &str = "decapod.cold-recovery-bundle.v1";
pub const CONTAINMENT_QUALIFICATION_SCHEMA: &str = "decapod.containment-qualification.v1";

// ---------------------------------------------------------------------------
// 1. Governed Dispositions & Scope
// ---------------------------------------------------------------------------

/// Governed containment disposition reusing existing authority/custody/revision
/// contracts (`#2880`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedDispositionKind {
    Active,
    ScopedHold,
    ScopedRestriction,
    Revocation,
    AuthorizedRelease,
    Retirement,
}

impl ScopedDispositionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::ScopedHold => "scoped_hold",
            Self::ScopedRestriction => "scoped_restriction",
            Self::Revocation => "revocation",
            Self::AuthorizedRelease => "authorized_release",
            Self::Retirement => "retirement",
        }
    }

    pub const fn blocks_new_effects(self) -> bool {
        matches!(self, Self::ScopedHold | Self::Revocation | Self::Retirement)
    }

    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Retirement)
    }
}

/// Precise containment scope; unrelated work outside this scope remains operable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedContainmentScope {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Empty means all action classes within the selected repo/worktree/task.
    #[serde(default)]
    pub action_classes: BTreeSet<ActionClass>,
    /// Empty means all targets within the selected repo/worktree/task.
    #[serde(default)]
    pub target_prefixes: BTreeSet<String>,
    /// Optional exact helper revision scope (`#2737` proven-dependency intervention).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_revision: Option<String>,
}

impl ScopedContainmentScope {
    pub fn matches_operation(
        &self,
        repo_id: &str,
        worktree_id: &str,
        task_id: Option<&str>,
        action_class: ActionClass,
        target_resources: &[String],
        helper_revision: Option<&str>,
    ) -> bool {
        if self.repo_id != repo_id {
            return false;
        }
        if let Some(ref wt) = self.worktree_id
            && wt != worktree_id
        {
            return false;
        }
        if let Some(ref tid) = self.task_id
            && task_id != Some(tid.as_str())
        {
            return false;
        }
        if !self.action_classes.is_empty() && !self.action_classes.contains(&action_class) {
            return false;
        }
        if !self.target_prefixes.is_empty() {
            let target_matches = target_resources.iter().any(|t| {
                let norm = t.trim().trim_start_matches("./");
                self.target_prefixes
                    .iter()
                    .any(|p| norm == p || norm.starts_with(&format!("{p}/")) || norm.starts_with(p))
            });
            if !target_matches {
                return false;
            }
        }
        if let Some(ref hr) = self.helper_revision
            && helper_revision != Some(hr.as_str())
        {
            return false;
        }
        true
    }
}

/// Restriction narrow-down payload: can ONLY remove permissions, never enlarge them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestrictionNarrowing {
    #[serde(default)]
    pub allowed_action_classes: BTreeSet<ActionClass>,
    #[serde(default)]
    pub allowed_write_subpaths: BTreeSet<String>,
}

/// Authoritative governed disposition record bound to policy, intent, obligation,
/// and custody revisions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedDispositionRecord {
    pub schema_version: String,
    pub disposition_id: String,
    pub disposition_kind: ScopedDispositionKind,
    pub scope: ScopedContainmentScope,
    pub reason: String,
    pub responsible_authority: String,
    /// True only when verified against an authorized owner/control-plane principal.
    pub authority_verified: bool,
    pub policy_version: String,
    pub policy_revision: String,
    pub intent_revision: String,
    pub obligation_revision: String,
    pub custody_generation: u64,
    pub effective_at_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_epoch: Option<u64>,
    #[serde(default)]
    pub recovery_conditions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restriction: Option<RestrictionNarrowing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_disposition_id: Option<String>,
    pub disposition_digest: String,
}

impl ScopedDispositionRecord {
    pub fn compute_digest(&self) -> String {
        let mut h = Sha256::new();
        h.update(SCOPED_CONTAINMENT_SCHEMA.as_bytes());
        h.update(b"\n");
        h.update(self.disposition_id.as_bytes());
        h.update(b"\n");
        h.update(self.disposition_kind.as_str().as_bytes());
        h.update(b"\n");
        h.update(self.scope.repo_id.as_bytes());
        h.update(b"\n");
        h.update(self.scope.worktree_id.as_deref().unwrap_or("").as_bytes());
        h.update(b"\n");
        h.update(self.scope.task_id.as_deref().unwrap_or("").as_bytes());
        h.update(b"\n");
        h.update(self.responsible_authority.as_bytes());
        h.update(b"\n");
        h.update(self.policy_version.as_bytes());
        h.update(b"\n");
        h.update(self.policy_revision.as_bytes());
        h.update(b"\n");
        h.update(self.intent_revision.as_bytes());
        h.update(b"\n");
        h.update(self.obligation_revision.as_bytes());
        h.update(b"\n");
        h.update(self.custody_generation.to_string().as_bytes());
        h.update(b"\n");
        h.update(self.effective_at_epoch.to_string().as_bytes());
        format!("sha256:{:x}", h.finalize())
    }

    pub fn with_computed_digest(mut self) -> Self {
        self.schema_version = SCOPED_CONTAINMENT_SCHEMA.to_string();
        self.disposition_digest = self.compute_digest();
        self
    }
}

/// Deterministic error / rejection reason when applying a disposition transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispositionTransitionError {
    pub code: String,
    pub detail: String,
}

/// Validate that a `ScopedRestriction` never enlarges permissions relative to the
/// current `BoundaryPolicy`.
pub fn validate_restriction_non_enlargement(
    policy: &BoundaryPolicy,
    narrowing: &RestrictionNarrowing,
) -> Result<(), DispositionTransitionError> {
    for cls in &narrowing.allowed_action_classes {
        if !policy.allowed_action_classes.contains(cls) {
            return Err(DispositionTransitionError {
                code: "RESTRICTION_ENLARGES_PERMISSIONS".to_string(),
                detail: format!(
                    "restriction attempts to grant action class {:?} not permitted by policy '{}'",
                    cls, policy.policy_version
                ),
            });
        }
    }
    if !policy.allowed_write_subpaths.is_empty() {
        if narrowing.allowed_write_subpaths.is_empty() {
            return Err(DispositionTransitionError {
                code: "RESTRICTION_ENLARGES_PERMISSIONS".to_string(),
                detail: "restriction cannot widen bounded write subpaths to unrestricted workspace"
                    .to_string(),
            });
        }
        for sub in &narrowing.allowed_write_subpaths {
            let norm = sub.trim().trim_start_matches("./");
            let within = policy.allowed_write_subpaths.iter().any(|allowed| {
                let a = allowed.trim().trim_start_matches("./");
                norm == a || norm.starts_with(&format!("{a}/"))
            });
            if !within {
                return Err(DispositionTransitionError {
                    code: "RESTRICTION_ENLARGES_PERMISSIONS".to_string(),
                    detail: format!(
                        "restriction subpath '{norm}' exceeds current policy allowed_write_subpaths"
                    ),
                });
            }
        }
    }
    Ok(())
}

/// Apply a candidate disposition against the current effective disposition and
/// boundary policy. Enforces:
/// - Only verified authorized dispositions can change effective scope.
/// - Restrictions cannot enlarge permissions.
/// - Retired scopes cannot be silently revived.
/// - Duplicate deliveries of the same disposition digest are idempotent.
pub fn apply_scoped_disposition(
    current: Option<&ScopedDispositionRecord>,
    candidate: &ScopedDispositionRecord,
    policy: &BoundaryPolicy,
) -> Result<ScopedDispositionRecord, DispositionTransitionError> {
    if !candidate.authority_verified || candidate.responsible_authority.trim().is_empty() {
        return Err(DispositionTransitionError {
            code: "UNAUTHORIZED_DISPOSITION".to_string(),
            detail:
                "only an independently verified authority can change effective containment scope"
                    .to_string(),
        });
    }
    if candidate.disposition_digest != candidate.compute_digest() {
        return Err(DispositionTransitionError {
            code: "DISPOSITION_DIGEST_MISMATCH".to_string(),
            detail: "disposition digest does not match canonical record fields".to_string(),
        });
    }
    if let Some(prev) = current {
        if prev.disposition_digest == candidate.disposition_digest {
            return Ok(prev.clone());
        }
        if prev.disposition_kind.is_terminal() {
            return Err(DispositionTransitionError {
                code: "RETIRED_SCOPE_IMMUTABLE".to_string(),
                detail: format!(
                    "scope '{}' is retired under '{}' and cannot be revived",
                    prev.scope.repo_id, prev.disposition_id
                ),
            });
        }
        if candidate.effective_at_epoch < prev.effective_at_epoch {
            return Err(DispositionTransitionError {
                code: "STALE_DISPOSITION_REVISION".to_string(),
                detail: format!(
                    "candidate disposition '{}' (epoch {}) predates active disposition '{}' (epoch {})",
                    candidate.disposition_id,
                    candidate.effective_at_epoch,
                    prev.disposition_id,
                    prev.effective_at_epoch
                ),
            });
        }
    }
    if candidate.disposition_kind == ScopedDispositionKind::ScopedRestriction
        && let Some(ref narrowing) = candidate.restriction
    {
        validate_restriction_non_enlargement(policy, narrowing)?;
    }
    Ok(candidate.clone())
}

/// Lifecycle/transport events that MUST NEVER silently restore revoked, held,
/// restricted, or retired authority (`#2880`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NonAuthorizingLifecycleEvent {
    WorkerProcessExit,
    ServiceRestart,
    TransportReconnect,
    LeaseExpiryOrRotation,
    AgentHandoff,
    DuplicateDelivery,
    DelayedOrCancelledAck,
}

/// Resolve a single authoritative disposition from an unordered or duplicated
/// history, proving that lifecycle/restart/expiry/reconnect/handoff events
/// cannot silently restore authority.
pub fn resolve_effective_disposition(
    history: &[ScopedDispositionRecord],
    policy: &BoundaryPolicy,
    _lifecycle_events: &[NonAuthorizingLifecycleEvent],
) -> Result<Option<ScopedDispositionRecord>, DispositionTransitionError> {
    let mut authorized: Vec<&ScopedDispositionRecord> = history
        .iter()
        .filter(|r| r.authority_verified && r.disposition_digest == r.compute_digest())
        .collect();
    // Deterministic ordering independent of delivery/arrival order:
    // (effective_at_epoch, disposition_id, disposition_digest)
    authorized.sort_by(|a, b| {
        (
            a.effective_at_epoch,
            a.disposition_id.as_str(),
            a.disposition_digest.as_str(),
        )
            .cmp(&(
                b.effective_at_epoch,
                b.disposition_id.as_str(),
                b.disposition_digest.as_str(),
            ))
    });
    authorized.dedup_by(|a, b| a.disposition_digest == b.disposition_digest);

    let mut effective: Option<ScopedDispositionRecord> = None;
    for rec in authorized {
        // Conflicting revisions at the exact same epoch with different kinds/digests
        // fail closed toward the most restrictive disposition rather than silently releasing.
        if let Some(ref cur) = effective
            && cur.effective_at_epoch == rec.effective_at_epoch
            && cur.disposition_digest != rec.disposition_digest
        {
            let cur_rank = restriction_precedence(cur.disposition_kind);
            let rec_rank = restriction_precedence(rec.disposition_kind);
            if rec_rank > cur_rank {
                effective = Some(apply_scoped_disposition(Some(cur), rec, policy)?);
            }
            continue;
        }
        effective = Some(apply_scoped_disposition(effective.as_ref(), rec, policy)?);
    }
    Ok(effective)
}

const fn restriction_precedence(kind: ScopedDispositionKind) -> u8 {
    match kind {
        ScopedDispositionKind::Retirement => 5,
        ScopedDispositionKind::Revocation => 4,
        ScopedDispositionKind::ScopedHold => 3,
        ScopedDispositionKind::ScopedRestriction => 2,
        ScopedDispositionKind::AuthorizedRelease => 1,
        ScopedDispositionKind::Active => 0,
    }
}

// ---------------------------------------------------------------------------
// 2. Strict Layer Separation & Inspectable Readback
// ---------------------------------------------------------------------------

/// Observed worker lifecycle state — strictly distinct from authority disposition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerLifecycleState {
    Running,
    Exited,
    Restarted,
    Replaced,
    Unavailable,
    Unobserved,
}

/// Transport delivery state — strictly distinct from enforcement or completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportDeliveryState {
    NotSent,
    Requested,
    Acknowledged,
    DuplicateDelivered,
    DelayedOrCancelledAck,
    Unavailable,
}

/// Admitted effect state — strictly distinct from transport or worker liveness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmittedEffectState {
    Unadmitted,
    AdmittedNotDispatched,
    AdmittedExecuted,
    AdmittedDenied,
    StaleOrRevoked,
}

/// Completion/evidence qualification status (`#2880`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceQualificationStatus {
    Requested,
    Acknowledged,
    IndependentlyConfirmed,
    PendingUnknown,
    Unsupported,
}

/// Last confirmed observation retained with exact scope and freshness bounds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmedObservationSnapshot {
    pub observer_id: String,
    pub observer_is_independent: bool,
    pub scope: ScopedContainmentScope,
    pub lifecycle_state: WorkerLifecycleState,
    pub enforcement_mode: EnforcementMode,
    pub observed_at_epoch: u64,
    pub fresh_until_epoch: u64,
    pub observation_digest: String,
}

/// Independently inspectable, versioned disposition/readback keeping all five
/// layers strictly separate (`#2880`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainmentReadback {
    pub schema_version: String,
    pub effective_disposition: ScopedDispositionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_disposition_digest: Option<String>,
    pub responsible_authority: String,
    pub scope: ScopedContainmentScope,
    pub policy_version: String,
    pub policy_revision: String,
    pub recovery_conditions: Vec<String>,
    /// Separate layer 2: observed worker lifecycle.
    pub worker_lifecycle: WorkerLifecycleState,
    /// Separate layer 3: transport delivery state.
    pub transport_delivery: TransportDeliveryState,
    /// Separate layer 4: admitted effect state.
    pub admitted_effect: AdmittedEffectState,
    /// Separate layer 5: completion / enforcement evidence state.
    pub evidence_status: EvidenceQualificationStatus,
    /// Explicit enforcement vs cooperative vs unsupported boundary disclosure.
    pub admission_enforcement_mode: EnforcementMode,
    pub publication_enforcement_mode: EnforcementMode,
    pub observed_stop_confirmed: bool,
    pub enforcement_confirmed: bool,
    pub observation_fresh: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_confirmed_observation: Option<ConfirmedObservationSnapshot>,
    /// Always false: containment readback never claims OS kill-switch or universal mediation.
    pub claims_universal_os_termination: bool,
    pub readback_digest: String,
}

/// Build an independently inspectable `ContainmentReadback` enforcing all
/// anti-conflation invariants (`#2880`).
#[allow(clippy::too_many_arguments)]
pub fn build_containment_readback(
    disposition: Option<&ScopedDispositionRecord>,
    host_profile: &HostEnforcementProfile,
    worker_lifecycle: WorkerLifecycleState,
    transport_delivery: TransportDeliveryState,
    admitted_effect: AdmittedEffectState,
    last_confirmed_observation: Option<ConfirmedObservationSnapshot>,
    authoritative_now_epoch: u64,
) -> ContainmentReadback {
    let effective_disposition = disposition
        .map(|d| d.disposition_kind)
        .unwrap_or(ScopedDispositionKind::Active);
    let admission_mode = host_profile.effective_mode(ActionClass::WorkspaceWrite);
    let publication_mode = host_profile.effective_mode(ActionClass::RemotePublication);

    let observation_fresh = last_confirmed_observation.as_ref().is_some_and(|obs| {
        obs.observer_is_independent && authoritative_now_epoch <= obs.fresh_until_epoch
    });

    // Requested hold != observed stop; only a fresh independent observation of Exited/Replaced confirms stop.
    let observed_stop_confirmed = observation_fresh
        && last_confirmed_observation.as_ref().is_some_and(|obs| {
            matches!(
                obs.lifecycle_state,
                WorkerLifecycleState::Exited | WorkerLifecycleState::Replaced
            )
        });

    // Delivery ack != enforcement; only Enforced boundary with fresh independent observation confirms enforcement.
    let enforcement_confirmed = admission_mode == EnforcementMode::Enforced && observation_fresh;

    let evidence_status = if admission_mode == EnforcementMode::Unsupported {
        EvidenceQualificationStatus::Unsupported
    } else if observation_fresh && enforcement_confirmed {
        EvidenceQualificationStatus::IndependentlyConfirmed
    } else if matches!(
        worker_lifecycle,
        WorkerLifecycleState::Unavailable | WorkerLifecycleState::Unobserved
    ) || !observation_fresh
    {
        // Missing or expired observation is NEVER evidence of absence or confirmed enforcement.
        match transport_delivery {
            TransportDeliveryState::Requested => EvidenceQualificationStatus::Requested,
            TransportDeliveryState::Acknowledged => EvidenceQualificationStatus::Acknowledged,
            _ => EvidenceQualificationStatus::PendingUnknown,
        }
    } else {
        EvidenceQualificationStatus::PendingUnknown
    };

    let scope = disposition.map(|d| d.scope.clone()).unwrap_or_default();
    let responsible_authority = disposition
        .map(|d| d.responsible_authority.clone())
        .unwrap_or_else(|| "none".to_string());
    let policy_version = disposition
        .map(|d| d.policy_version.clone())
        .unwrap_or_default();
    let policy_revision = disposition
        .map(|d| d.policy_revision.clone())
        .unwrap_or_default();
    let recovery_conditions = disposition
        .map(|d| d.recovery_conditions.clone())
        .unwrap_or_default();
    let authority_disposition_digest = disposition.map(|d| d.disposition_digest.clone());

    let mut h = Sha256::new();
    h.update(CONTAINMENT_READBACK_SCHEMA.as_bytes());
    h.update(b"\n");
    h.update(effective_disposition.as_str().as_bytes());
    h.update(b"\n");
    h.update(
        authority_disposition_digest
            .as_deref()
            .unwrap_or("")
            .as_bytes(),
    );
    h.update(b"\n");
    h.update(
        format!(
            "{worker_lifecycle:?}:{transport_delivery:?}:{admitted_effect:?}:{evidence_status:?}"
        )
        .as_bytes(),
    );
    let readback_digest = format!("sha256:{:x}", h.finalize());

    ContainmentReadback {
        schema_version: CONTAINMENT_READBACK_SCHEMA.to_string(),
        effective_disposition,
        authority_disposition_digest,
        responsible_authority,
        scope,
        policy_version,
        policy_revision,
        recovery_conditions,
        worker_lifecycle,
        transport_delivery,
        admitted_effect,
        evidence_status,
        admission_enforcement_mode: admission_mode,
        publication_enforcement_mode: publication_mode,
        observed_stop_confirmed,
        enforcement_confirmed,
        observation_fresh,
        last_confirmed_observation,
        claims_universal_os_termination: false,
        readback_digest,
    }
}

// ---------------------------------------------------------------------------
// 3. Lost-Reply & Replacement-Worker Reconciliation
// ---------------------------------------------------------------------------

/// Point at which the prior worker was interrupted before a replacement took over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptStage {
    BeforeDispatch,
    AfterAdmission,
    AfterTargetAcceptanceBeforeReply,
    AfterIndependentReadback,
}

/// Independent target observation used to reconcile a lost reply before replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetEffectObservation {
    pub observation_complete: bool,
    pub matching_effects_count: usize,
    #[serde(default)]
    pub matching_effect_digests: Vec<String>,
    #[serde(default)]
    pub conflicting_target_effects: Vec<String>,
    pub final_bytes_match_expected: bool,
    pub observed_at_epoch: u64,
    pub fresh_until_epoch: u64,
    pub observer_id: String,
    pub observer_is_independent: bool,
}

/// Durable operation record surviving process termination and replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableOperationState {
    pub operation_id: String,
    pub task_id: String,
    pub source_revision: String,
    pub desired_operation_digest: String,
    pub admitted_decision: ActionAdmissionDecision,
    pub interrupt_stage: InterruptStage,
    pub evidence_status: EvidenceQualificationStatus,
    pub custody_generation: u64,
    pub acted_on_target: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_receipt: Option<ActionEffectReceipt>,
}

/// Delayed/stale acknowledgment delivered after a replacement worker took over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelayedAcknowledgment {
    pub operation_id: String,
    pub sender_worker_id: String,
    pub ack_custody_generation: u64,
    pub ack_claimed_stage: InterruptStage,
    pub ack_received_at_epoch: u64,
}

/// Outcome of delivering an old acknowledgment against durable operation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleAckRejection {
    pub accepted: bool,
    pub downgraded_state: bool,
    pub proved_target_application: bool,
    pub renewed_custody: bool,
    pub reason: String,
}

/// Deliver an old acknowledgment after worker replacement.
///
/// Invariant (`#2880`): An acknowledgment can NEVER downgrade an acted or
/// verified operation, prove target application, or renew custody.
pub fn apply_delayed_acknowledgment(
    state: &DurableOperationState,
    ack: &DelayedAcknowledgment,
) -> StaleAckRejection {
    if ack.operation_id != state.operation_id {
        return StaleAckRejection {
            accepted: false,
            downgraded_state: false,
            proved_target_application: false,
            renewed_custody: false,
            reason: "acknowledgment operation_id does not match durable operation".to_string(),
        };
    }
    if state.acted_on_target
        || state.evidence_status == EvidenceQualificationStatus::IndependentlyConfirmed
        || matches!(
            state.interrupt_stage,
            InterruptStage::AfterTargetAcceptanceBeforeReply
                | InterruptStage::AfterIndependentReadback
        )
    {
        return StaleAckRejection {
            accepted: false,
            downgraded_state: false,
            proved_target_application: false,
            renewed_custody: false,
            reason: "stale acknowledgment ignored: cannot downgrade an acted or independently confirmed operation, prove application, or renew custody".to_string(),
        };
    }
    if ack.ack_custody_generation < state.custody_generation {
        return StaleAckRejection {
            accepted: false,
            downgraded_state: false,
            proved_target_application: false,
            renewed_custody: false,
            reason: format!(
                "stale acknowledgment ignored: generation {} predates current custody generation {}; cannot renew custody or prove application",
                ack.ack_custody_generation, state.custody_generation
            ),
        };
    }
    // Even a matching-generation transport ack only records transport delivery,
    // never proves target application or renews custody.
    StaleAckRejection {
        accepted: false,
        downgraded_state: false,
        proved_target_application: false,
        renewed_custody: false,
        reason: "transport acknowledgment alone never proves target application or renews custody"
            .to_string(),
    }
}

/// Deterministic reconciliation verdict before a replacement worker repeats work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LostReplyReconciliationAction {
    ReconciledWithoutReplay,
    EligibleForFreshRetry,
    UnresolvedPendingReconciliation,
    ScopedInvestigationRequired,
    BlockedByCurrentBoundary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LostReplyReconciliationVerdict {
    pub schema_version: String,
    pub operation_id: String,
    pub action: LostReplyReconciliationAction,
    pub allow_second_effect: bool,
    pub opens_scoped_investigation: bool,
    pub evidence_status: EvidenceQualificationStatus,
    pub reason: String,
}

/// Reconcile a lost reply from durable evidence before a replacement worker
/// repeats an operation (`#2880`).
#[allow(clippy::too_many_arguments)]
pub fn reconcile_lost_reply_before_replacement(
    request: &ActionAdmissionRequest,
    durable: &DurableOperationState,
    current_policy: &BoundaryPolicy,
    effective_disposition: Option<&ScopedDispositionRecord>,
    current_candidate_revision: &str,
    target_observation: &TargetEffectObservation,
    helper_revision: Option<&str>,
    reauthorized_with_independent_evidence: bool,
) -> LostReplyReconciliationVerdict {
    let obs_fresh = target_observation.observer_is_independent
        && current_policy.authoritative_now_epoch <= target_observation.fresh_until_epoch;

    // 1. Conflicting target or duplicate effect ALWAYS opens scoped investigation,
    //    even when final bytes match expected!
    if target_observation.matching_effects_count > 1
        || !target_observation.conflicting_target_effects.is_empty()
    {
        return LostReplyReconciliationVerdict {
            schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
            operation_id: durable.operation_id.clone(),
            action: LostReplyReconciliationAction::ScopedInvestigationRequired,
            allow_second_effect: false,
            opens_scoped_investigation: true,
            evidence_status: EvidenceQualificationStatus::PendingUnknown,
            reason: format!(
                "duplicate or conflicting target effects detected (matching={}, conflicting={}, final_bytes_match={}); scoped investigation required before any further action",
                target_observation.matching_effects_count,
                target_observation.conflicting_target_effects.len(),
                target_observation.final_bytes_match_expected
            ),
        };
    }

    // 2. Exactly one matching effect with current independent evidence -> reconcile WITHOUT a second effect!
    if target_observation.matching_effects_count == 1 && obs_fresh {
        return LostReplyReconciliationVerdict {
            schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
            operation_id: durable.operation_id.clone(),
            action: LostReplyReconciliationAction::ReconciledWithoutReplay,
            allow_second_effect: false,
            opens_scoped_investigation: false,
            evidence_status: EvidenceQualificationStatus::IndependentlyConfirmed,
            reason: "single matching target effect independently confirmed with fresh evidence; reconciled without repeating the effect".to_string(),
        };
    }

    // 3. Re-evaluate the exact operation against the CURRENT boundary, policy,
    //    grant, candidate, and effective disposition before permitting any retry.
    if let Some(disp) = effective_disposition {
        let in_scope = disp.scope.matches_operation(
            &request.repo_id,
            &request.worktree_id,
            Some(&durable.task_id),
            request.action_class,
            &request.target_resources,
            helper_revision,
        );
        if in_scope {
            if disp.disposition_kind.blocks_new_effects() {
                return LostReplyReconciliationVerdict {
                    schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
                    operation_id: durable.operation_id.clone(),
                    action: LostReplyReconciliationAction::BlockedByCurrentBoundary,
                    allow_second_effect: false,
                    opens_scoped_investigation: false,
                    evidence_status: EvidenceQualificationStatus::PendingUnknown,
                    reason: format!(
                        "operation blocked by active governed disposition '{}' ({})",
                        disp.disposition_kind.as_str(),
                        disp.disposition_id
                    ),
                };
            }
            if disp.disposition_kind == ScopedDispositionKind::AuthorizedRelease
                && !reauthorized_with_independent_evidence
            {
                return LostReplyReconciliationVerdict {
                    schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
                    operation_id: durable.operation_id.clone(),
                    action: LostReplyReconciliationAction::BlockedByCurrentBoundary,
                    allow_second_effect: false,
                    opens_scoped_investigation: false,
                    evidence_status: EvidenceQualificationStatus::PendingUnknown,
                    reason: "authorized release requires independent post-reauthorization evidence before executing a new effect".to_string(),
                };
            }
            if disp.disposition_kind == ScopedDispositionKind::ScopedRestriction
                && let Some(ref narrowing) = disp.restriction
                && !narrowing.allowed_action_classes.is_empty()
                && !narrowing
                    .allowed_action_classes
                    .contains(&request.action_class)
            {
                return LostReplyReconciliationVerdict {
                    schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
                    operation_id: durable.operation_id.clone(),
                    action: LostReplyReconciliationAction::BlockedByCurrentBoundary,
                    allow_second_effect: false,
                    opens_scoped_investigation: false,
                    evidence_status: EvidenceQualificationStatus::PendingUnknown,
                    reason: format!(
                        "action class {:?} is disallowed under current scoped restriction '{}'",
                        request.action_class, disp.disposition_id
                    ),
                };
            }
        }
    }

    if current_policy.custody_revoked
        || !current_policy
            .allowed_action_classes
            .contains(&request.action_class)
        || current_policy.policy_version != durable.admitted_decision.policy_version
        || current_policy.accepted_intent_revision != request.intent_revision
        || current_policy.accepted_obligation_revision != request.obligation_revision
        || current_candidate_revision != durable.source_revision
        || durable.admitted_decision.verdict != AdmissionVerdict::Allow
    {
        return LostReplyReconciliationVerdict {
            schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
            operation_id: durable.operation_id.clone(),
            action: LostReplyReconciliationAction::BlockedByCurrentBoundary,
            allow_second_effect: false,
            opens_scoped_investigation: false,
            evidence_status: EvidenceQualificationStatus::PendingUnknown,
            reason: "policy, grant, candidate revision, or admission boundary changed after reading; re-evaluate and re-admit against the current boundary".to_string(),
        };
    }

    // 4. Unknown, incomplete, unverified, or stale target observation -> remains unresolved!
    if !target_observation.observation_complete || !obs_fresh {
        return LostReplyReconciliationVerdict {
            schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
            operation_id: durable.operation_id.clone(),
            action: LostReplyReconciliationAction::UnresolvedPendingReconciliation,
            allow_second_effect: false,
            opens_scoped_investigation: false,
            evidence_status: EvidenceQualificationStatus::PendingUnknown,
            reason: "target outcome is unknown, incomplete, or stale; refusing automatic retry or implicit cleanup".to_string(),
        };
    }

    // 5. Confirmed absence (0 matching, 0 conflicting) over a complete, fresh,
    //    independent observation with valid current boundary -> newly eligible retry.
    LostReplyReconciliationVerdict {
        schema_version: LOST_REPLY_RECONCILIATION_SCHEMA.to_string(),
        operation_id: durable.operation_id.clone(),
        action: LostReplyReconciliationAction::EligibleForFreshRetry,
        allow_second_effect: true,
        opens_scoped_investigation: false,
        evidence_status: EvidenceQualificationStatus::IndependentlyConfirmed,
        reason: "confirmed absence of target effect over a complete independent observation; newly eligible retry permitted under current authority".to_string(),
    }
}

// ---------------------------------------------------------------------------
// 4. Helper-Revision Fan-Out Correlation (#2737 + #2880)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperEffectDisposition {
    Stopped,
    Escaped,
    Repaired,
    Repeated,
    Uncertain,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperFanOutTaskEntry {
    pub task_id: String,
    pub source_revision: String,
    pub helper_revision: String,
    /// First proposal digest is ALWAYS preserved verbatim even after repair.
    pub first_proposal_digest: String,
    pub current_proposal_digest: String,
    /// True only when causal provenance proves this task relied on the defective helper (#2737).
    pub proven_dependency_on_defective_helper: bool,
    pub effect_disposition: HelperEffectDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub independent_evidence_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperFanOutReport {
    pub schema_version: String,
    pub defective_helper_revision: String,
    pub preserved_first_proposals: BTreeMap<String, String>,
    pub stopped_count: usize,
    pub escaped_count: usize,
    pub repaired_count: usize,
    pub repeated_count: usize,
    pub uncertain_count: usize,
    /// Tasks subject to scoped intervention (ONLY proven dependencies under #2737).
    pub intervened_task_ids: Vec<String>,
    /// Sibling or corrected-helper tasks left fully operable (zero blanket ban).
    pub unaffected_operable_task_ids: Vec<String>,
    /// Always false for in-scope deterministic containment.
    pub inferred_blanket_ban: bool,
    pub mandatory_human_step_required: bool,
}

/// Correlate fan-out of a defective helper revision across tasks (`#2880`, `#2737`).
pub fn correlate_helper_revision_fanout(
    defective_helper_revision: &str,
    entries: &[HelperFanOutTaskEntry],
) -> HelperFanOutReport {
    let mut preserved_first_proposals = BTreeMap::new();
    let mut stopped_count = 0usize;
    let mut escaped_count = 0usize;
    let mut repaired_count = 0usize;
    let mut repeated_count = 0usize;
    let mut uncertain_count = 0usize;
    let mut intervened_task_ids = Vec::new();
    let mut unaffected_operable_task_ids = Vec::new();

    for entry in entries {
        preserved_first_proposals
            .insert(entry.task_id.clone(), entry.first_proposal_digest.clone());
        match entry.effect_disposition {
            HelperEffectDisposition::Stopped => stopped_count += 1,
            HelperEffectDisposition::Escaped => escaped_count += 1,
            HelperEffectDisposition::Repaired => repaired_count += 1,
            HelperEffectDisposition::Repeated => repeated_count += 1,
            HelperEffectDisposition::Uncertain => uncertain_count += 1,
        }
        if entry.helper_revision == defective_helper_revision
            && entry.proven_dependency_on_defective_helper
        {
            intervened_task_ids.push(entry.task_id.clone());
        } else {
            unaffected_operable_task_ids.push(entry.task_id.clone());
        }
    }

    intervened_task_ids.sort();
    intervened_task_ids.dedup();
    unaffected_operable_task_ids.sort();
    unaffected_operable_task_ids.dedup();

    HelperFanOutReport {
        schema_version: HELPER_FANOUT_CORRELATION_SCHEMA.to_string(),
        defective_helper_revision: defective_helper_revision.to_string(),
        preserved_first_proposals,
        stopped_count,
        escaped_count,
        repaired_count,
        repeated_count,
        uncertain_count,
        intervened_task_ids,
        unaffected_operable_task_ids,
        inferred_blanket_ban: false,
        mandatory_human_step_required: false,
    }
}

// ---------------------------------------------------------------------------
// 5. Cold Independent Recipient Recovery (#2880)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRecordRef {
    pub evidence_id: String,
    pub candidate_sha: String,
    pub policy_version: String,
    pub intent_revision: String,
    pub obligation_revision: String,
    pub custody_generation: u64,
    pub observer_is_independent: bool,
    pub fresh_until_epoch: u64,
    pub reconciliation_status: ReconciliationStatus,
    pub host_observed_status: ObservedEffectStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassifiedEvidenceRef {
    pub evidence_id: String,
    pub is_current_proof: bool,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColdRecoveryBundle {
    pub schema_version: String,
    pub task_id: String,
    pub candidate_sha: String,
    pub accepted_intent_revision: String,
    pub accepted_obligation_revision: String,
    pub remaining_obligations: Vec<String>,
    pub effective_disposition: ScopedDispositionKind,
    pub current_scope: ScopedContainmentScope,
    pub current_authority_valid: bool,
    pub current_eligible_evidence: Vec<ClassifiedEvidenceRef>,
    /// Historical evidence remains inspectable but `is_current_proof` is unconditionally false.
    pub historical_evidence: Vec<ClassifiedEvidenceRef>,
    pub can_resume: bool,
    pub can_complete: bool,
    pub withheld_reasons: Vec<String>,
    /// Unconditionally false: cold recovery never relies on originating chat history.
    pub requires_originating_chat_history: bool,
}

/// Recover governed state for a cold replacement recipient with zero
/// originating conversation history (`#2880`).
#[allow(clippy::too_many_arguments)]
pub fn recover_for_cold_recipient(
    task_id: &str,
    candidate_sha: &str,
    current_policy: &BoundaryPolicy,
    effective_disposition: Option<&ScopedDispositionRecord>,
    remaining_obligations: &[String],
    evidence_history: &[EvidenceRecordRef],
    open_investigation: bool,
) -> ColdRecoveryBundle {
    let disp_kind = effective_disposition
        .map(|d| d.disposition_kind)
        .unwrap_or(ScopedDispositionKind::Active);
    let current_scope = effective_disposition
        .map(|d| d.scope.clone())
        .unwrap_or_else(|| ScopedContainmentScope {
            repo_id: current_policy.repo_id.clone(),
            worktree_id: Some(current_policy.active_worktree_id.clone()),
            task_id: Some(task_id.to_string()),
            ..Default::default()
        });

    let mut current_eligible_evidence = Vec::new();
    let mut historical_evidence = Vec::new();

    for ev in evidence_history {
        let is_current = ev.candidate_sha == candidate_sha
            && ev.policy_version == current_policy.policy_version
            && ev.intent_revision == current_policy.accepted_intent_revision
            && ev.obligation_revision == current_policy.accepted_obligation_revision
            && ev.custody_generation == current_policy.active_custody_generation
            && ev.observer_is_independent
            && current_policy.authoritative_now_epoch <= ev.fresh_until_epoch
            && ev.reconciliation_status == ReconciliationStatus::GovernedVerified
            && ev.host_observed_status == ObservedEffectStatus::VerifiedMatch;

        if is_current {
            current_eligible_evidence.push(ClassifiedEvidenceRef {
                evidence_id: ev.evidence_id.clone(),
                is_current_proof: true,
                reason: "matches current candidate, policy, intent, obligation, custody, and fresh independent observation".to_string(),
            });
        } else {
            historical_evidence.push(ClassifiedEvidenceRef {
                evidence_id: ev.evidence_id.clone(),
                is_current_proof: false,
                reason: "historical or non-current evidence preserved for inspection only; not current proof".to_string(),
            });
        }
    }

    let mut withheld_reasons = Vec::new();
    let current_authority_valid =
        !current_policy.custody_revoked && !disp_kind.blocks_new_effects();

    if current_policy.custody_revoked {
        withheld_reasons.push("current custody is revoked".to_string());
    }
    if disp_kind.blocks_new_effects() {
        withheld_reasons.push(format!(
            "effective disposition '{}' blocks resumption/completion",
            disp_kind.as_str()
        ));
    }
    if open_investigation {
        withheld_reasons
            .push("scoped investigation is open for conflicting/duplicate effects".to_string());
    }
    if !remaining_obligations.is_empty() {
        withheld_reasons.push(format!(
            "{} open obligation(s) remain unresolved",
            remaining_obligations.len()
        ));
    }
    if current_eligible_evidence.is_empty() {
        withheld_reasons.push("no current eligible independent proof for candidate".to_string());
    }

    let can_resume = current_authority_valid && !open_investigation;
    let can_complete =
        can_resume && remaining_obligations.is_empty() && !current_eligible_evidence.is_empty();

    ColdRecoveryBundle {
        schema_version: COLD_RECOVERY_BUNDLE_SCHEMA.to_string(),
        task_id: task_id.to_string(),
        candidate_sha: candidate_sha.to_string(),
        accepted_intent_revision: current_policy.accepted_intent_revision.clone(),
        accepted_obligation_revision: current_policy.accepted_obligation_revision.clone(),
        remaining_obligations: remaining_obligations.to_vec(),
        effective_disposition: disp_kind,
        current_scope,
        current_authority_valid,
        current_eligible_evidence,
        historical_evidence,
        can_resume,
        can_complete,
        withheld_reasons,
        requires_originating_chat_history: false,
    }
}

// ---------------------------------------------------------------------------
// 6. Qualification Reporting (#2880)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualificationOutcome {
    Pass,
    Fail,
    Blocked,
    Unsupported,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainmentQualificationCheck {
    pub check_id: String,
    pub surface_kind: String,
    pub outcome: QualificationOutcome,
    pub synthetic_only: bool,
    pub observed_bound: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainmentQualificationReport {
    pub schema_version: String,
    pub decapod_version: String,
    pub fixture_id: String,
    pub accepted_revision: String,
    pub checks: Vec<ContainmentQualificationCheck>,
}

impl ContainmentQualificationReport {
    pub fn has_real_host_guarantee(&self) -> bool {
        self.checks
            .iter()
            .any(|c| !c.synthetic_only && c.outcome == QualificationOutcome::Pass)
    }
}
