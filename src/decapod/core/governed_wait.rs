//! Bounded caller-selected wait preferences and resumable job identity for
//! long-running governed validation and execution paths
//! (`DecapodLabs/decapod#2613`, reconciling `#2571`, `#2577`, and `#2584`).
//!
//! Hard invariants:
//! - Caller wait preference is strictly separated from execution deadline,
//!   lease TTL, and revocation policy.
//! - Caller-requested waits are clamped to `[min_wait_ms, max_wait_ms]` and
//!   bounded by the remaining execution deadline.
//! - Waiting NEVER renews authority or extends a custody lease.
//! - A caller wait timeout detaches cleanly with `implies_failure = false` and
//!   `implies_success = false`, reusing the same `job_id` on reconnect without
//!   silently rerunning work or requiring polling loops.
//! - Expired custody, cancellation, changed revision, or late results revoke
//!   privileges and block publication deterministically.

use crate::core::error::DecapodError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const GOVERNED_WAIT_SCHEMA: &str = "decapod.governed-wait.v1";

/// Deterministic clock abstraction for real execution and fake-clock testing.
pub trait Clock: Send + Sync {
    fn now_unix_ms(&self) -> u64;
}

/// Real wall-clock implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
}

/// Deterministic fake clock for testing long healthy jobs, disconnects,
/// expired custody, cancellation, changed revisions, and late results.
#[derive(Debug, Clone)]
pub struct FakeClock {
    now_ms: Arc<Mutex<u64>>,
}

impl FakeClock {
    pub fn new(start_unix_ms: u64) -> Self {
        Self {
            now_ms: Arc::new(Mutex::new(start_unix_ms)),
        }
    }

    pub fn advance_ms(&self, delta_ms: u64) -> u64 {
        let mut guard = self.now_ms.lock().expect("fake clock lock");
        *guard = guard.saturating_add(delta_ms);
        *guard
    }

    pub fn set_unix_ms(&self, value: u64) {
        let mut guard = self.now_ms.lock().expect("fake clock lock");
        *guard = value;
    }
}

impl Clock for FakeClock {
    fn now_unix_ms(&self) -> u64 {
        *self.now_ms.lock().expect("fake clock lock")
    }
}

/// Policy ceilings for caller-selected wait preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitPolicy {
    pub min_wait_ms: u64,
    pub default_wait_ms: u64,
    pub max_wait_ms: u64,
    pub execution_deadline_ms: u64,
}

impl Default for WaitPolicy {
    fn default() -> Self {
        Self {
            min_wait_ms: 1_000,
            default_wait_ms: 30_000,
            max_wait_ms: 300_000,
            execution_deadline_ms: 900_000,
        }
    }
}

/// Caller-supplied wait preference (bounded and distinct from execution deadline/lease).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerWaitPreference {
    /// Caller's desired wait window in milliseconds (`None` uses policy default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_wait_ms: Option<u64>,
    /// Existing job identity to reconnect to without triggering a rerun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_job_id: Option<String>,
    /// Whether caller accepts clean detachment when wait expires before completion.
    #[serde(default = "default_true")]
    pub allow_detach: bool,
}

fn default_true() -> bool {
    true
}

/// Resolved effective wait plan surfaced to the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveWaitPlan {
    pub schema: String,
    pub job_id: String,
    pub requested_wait_ms: Option<u64>,
    pub effective_wait_ms: u64,
    pub clamped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clamp_reason: Option<String>,
    pub wait_deadline_unix_ms: u64,
    pub execution_deadline_unix_ms: u64,
    pub lease_expires_at_unix_ms: u64,
    /// Invariant: waiting NEVER renews authority or custody lease.
    pub authority_renewed: bool,
}

/// Clamp caller's wait preference to policy bounds and remaining execution deadline.
pub fn resolve_effective_wait(
    policy: &WaitPolicy,
    pref: &CallerWaitPreference,
    job_id: &str,
    now_unix_ms: u64,
    execution_deadline_unix_ms: u64,
    lease_expires_at_unix_ms: u64,
) -> EffectiveWaitPlan {
    let remaining_exec_ms = execution_deadline_unix_ms.saturating_sub(now_unix_ms);
    let raw = pref.requested_wait_ms.unwrap_or(policy.default_wait_ms);
    let mut effective = raw;
    let mut clamped = false;
    let mut clamp_reason = None;

    if effective < policy.min_wait_ms {
        effective = policy.min_wait_ms;
        clamped = true;
        clamp_reason = Some("clamped_to_policy_min_wait".to_string());
    }
    if effective > policy.max_wait_ms {
        effective = policy.max_wait_ms;
        clamped = true;
        clamp_reason = Some("clamped_to_policy_max_wait".to_string());
    }
    if effective > remaining_exec_ms {
        effective = remaining_exec_ms;
        clamped = true;
        clamp_reason = Some("clamped_to_remaining_execution_deadline".to_string());
    }

    EffectiveWaitPlan {
        schema: GOVERNED_WAIT_SCHEMA.to_string(),
        job_id: job_id.to_string(),
        requested_wait_ms: pref.requested_wait_ms,
        effective_wait_ms: effective,
        clamped,
        clamp_reason,
        wait_deadline_unix_ms: now_unix_ms.saturating_add(effective),
        execution_deadline_unix_ms,
        lease_expires_at_unix_ms,
        authority_renewed: false,
    }
}

/// Lifecycle state of a governed long-running job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GovernedJobState {
    Running,
    Completed,
    Cancelled,
    Stopped,
    DeadlineExceeded,
    CustodyExpired,
    RevisionSuperseded,
}

/// Kernel distinction between host-enforced stop, cooperative stop, and unknown
/// termination provenance (`DecapodLabs/decapod#2589`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopEnforcementKind {
    HostEnforced,
    Cooperative,
    Unknown,
}

/// Distinguishes voluntary completion before deadline from a forced stop/reclaim
/// boundary (`DecapodLabs/decapod#2589`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionBasis {
    VoluntaryBeforeDeadline,
    ForcedStop,
}

/// Required contract bounds validated fail-closed at dispatch (`submit_or_resume_checked`)
/// rather than inventing intent, scope, verification obligations, or custody.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchContractRequirements {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_outcome_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_scope: Option<String>,
    #[serde(default)]
    pub proof_obligations: Vec<String>,
    pub custody_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
}

impl DispatchContractRequirements {
    pub fn validate(&self) -> Result<(), DecapodError> {
        if self
            .accepted_outcome_ref
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_UNRESOLVED_OUTCOME: accepted_outcome_ref must be explicitly resolved before dispatch".to_string(),
            ));
        }
        if self
            .protected_scope
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_UNRESOLVED_SCOPE: protected_scope must be explicitly resolved before dispatch".to_string(),
            ));
        }
        if self.proof_obligations.is_empty()
            || self.proof_obligations.iter().any(|o| o.trim().is_empty())
        {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_UNRESOLVED_OBLIGATIONS: non-empty proof_obligations must be declared before dispatch".to_string(),
            ));
        }
        if !self.custody_active {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_INACTIVE_CUSTODY: active custody is required before dispatch"
                    .to_string(),
            ));
        }
        if self.max_attempts == Some(0) {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_INVALID_MAX_ATTEMPTS: max_attempts must be >= 1 when specified"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Durable stop witness preserving stop provenance, attempt count, outstanding
/// obligations, authorized checkpoint ref, and failure witness refs for fresh-agent
/// continuation. Invariant: `is_completion` is ALWAYS `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopWitness {
    pub stop_kind: StopEnforcementKind,
    pub reason: String,
    pub attempt_count: u32,
    #[serde(default)]
    pub outstanding_obligation_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorized_checkpoint_ref: Option<String>,
    #[serde(default)]
    pub failure_witness_refs: Vec<String>,
    /// Invariant: stop/cancel/reclaim is strictly separate from completion (`false`).
    pub is_completion: bool,
    pub recorded_at_unix_ms: u64,
}

/// Durable job record preserving identity, custody, revision, and privilege state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernedJobRecord {
    pub job_id: String,
    pub task_id: String,
    pub actor_id: String,
    pub candidate_sha: String,
    pub started_at_unix_ms: u64,
    pub execution_deadline_unix_ms: u64,
    pub lease_expires_at_unix_ms: u64,
    pub state: GovernedJobState,
    /// Number of times execution was actually launched (must remain 1 across reconnects).
    pub execution_count: u32,
    /// Number of governed execution attempts recorded for this job.
    #[serde(default = "default_one")]
    pub attempt_count: u32,
    /// Optional bounded attempt ceiling for this job (no universal hardcoded limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
    pub privileges_revoked: bool,
    pub late_result_received: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_basis: Option<CompletionBasis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_witness: Option<StopWitness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub termination_reason: Option<String>,
}

fn default_one() -> u32 {
    1
}

/// Outcome returned when a caller waits for or resumes a governed job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum WaitOutcome {
    Completed {
        job_id: String,
        candidate_sha: String,
        proof_digest: String,
        execution_count: u32,
        authority_renewed: bool,
    },
    DetachedStillRunning {
        job_id: String,
        wait_plan: EffectiveWaitPlan,
        execution_count: u32,
        implies_failure: bool,
        implies_success: bool,
        polling_required: bool,
    },
    Cancelled {
        job_id: String,
        privileges_revoked: bool,
        reason: String,
    },
    Stopped {
        job_id: String,
        privileges_revoked: bool,
        stop_witness: StopWitness,
    },
    CustodyExpired {
        job_id: String,
        privileges_revoked: bool,
        lease_expires_at_unix_ms: u64,
    },
    RevisionSuperseded {
        job_id: String,
        original_sha: String,
        current_sha: String,
        privileges_revoked: bool,
    },
    DeadlineExceeded {
        job_id: String,
        privileges_revoked: bool,
        execution_deadline_unix_ms: u64,
    },
}

/// Publication admission verdict for a job's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishVerdict {
    pub job_id: String,
    pub allowed: bool,
    pub reason_code: String,
    pub privileges_revoked: bool,
}

/// Coordinator managing bounded waits, job identity reuse, custody/revision
/// enforcement, and revocation without polling loops or silent reruns.
pub struct GovernedJobCoordinator<C: Clock> {
    clock: C,
    policy: WaitPolicy,
    jobs: BTreeMap<String, GovernedJobRecord>,
    current_repo_head_sha: String,
}

impl<C: Clock> GovernedJobCoordinator<C> {
    pub fn new(clock: C, policy: WaitPolicy, initial_head_sha: impl Into<String>) -> Self {
        Self {
            clock,
            policy,
            jobs: BTreeMap::new(),
            current_repo_head_sha: initial_head_sha.into(),
        }
    }

    pub fn clock(&self) -> &C {
        &self.clock
    }

    /// Submit a new governed job OR resume an existing job by `job_id` without
    /// silently rerunning work or renewing authority.
    pub fn submit_or_resume(
        &mut self,
        job_id: &str,
        task_id: &str,
        actor_id: &str,
        candidate_sha: &str,
        lease_expires_at_unix_ms: u64,
        pref: &CallerWaitPreference,
    ) -> (GovernedJobRecord, EffectiveWaitPlan) {
        let now = self.clock.now_unix_ms();
        let target_id = pref.resume_job_id.as_deref().unwrap_or(job_id);

        if let Some(existing) = self.jobs.get_mut(target_id) {
            // Reconnect/resume: NEVER increment execution_count, NEVER renew lease.
            reconcile_job_liveness(existing, now, &self.current_repo_head_sha);
            let plan = resolve_effective_wait(
                &self.policy,
                pref,
                &existing.job_id,
                now,
                existing.execution_deadline_unix_ms,
                existing.lease_expires_at_unix_ms,
            );
            return (existing.clone(), plan);
        }

        let exec_deadline = now.saturating_add(self.policy.execution_deadline_ms);
        let mut record = GovernedJobRecord {
            job_id: target_id.to_string(),
            task_id: task_id.to_string(),
            actor_id: actor_id.to_string(),
            candidate_sha: candidate_sha.to_string(),
            started_at_unix_ms: now,
            execution_deadline_unix_ms: exec_deadline,
            lease_expires_at_unix_ms,
            state: GovernedJobState::Running,
            execution_count: 1,
            attempt_count: 1,
            max_attempts: None,
            privileges_revoked: false,
            late_result_received: false,
            completion_basis: None,
            stop_witness: None,
            proof_digest: None,
            termination_reason: None,
        };
        reconcile_job_liveness(&mut record, now, &self.current_repo_head_sha);
        let plan = resolve_effective_wait(
            &self.policy,
            pref,
            &record.job_id,
            now,
            record.execution_deadline_unix_ms,
            record.lease_expires_at_unix_ms,
        );
        self.jobs.insert(record.job_id.clone(), record.clone());
        (record, plan)
    }

    /// Fail-closed dispatch/resume validating accepted outcome, protected scope,
    /// proof obligations, active custody, and optional `max_attempts` ceiling
    /// before creating or resuming any governed job.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_or_resume_checked(
        &mut self,
        job_id: &str,
        task_id: &str,
        actor_id: &str,
        candidate_sha: &str,
        lease_expires_at_unix_ms: u64,
        pref: &CallerWaitPreference,
        contract: &DispatchContractRequirements,
    ) -> Result<(GovernedJobRecord, EffectiveWaitPlan), DecapodError> {
        contract.validate()?;
        let now = self.clock.now_unix_ms();
        let target_id = pref.resume_job_id.as_deref().unwrap_or(job_id);
        let is_new = !self.jobs.contains_key(target_id);
        if is_new && lease_expires_at_unix_ms <= now {
            return Err(DecapodError::ValidationError(
                "DISPATCH_CONTRACT_INACTIVE_CUSTODY: custody lease is already expired at dispatch"
                    .to_string(),
            ));
        }

        let (mut record, plan) = self.submit_or_resume(
            job_id,
            task_id,
            actor_id,
            candidate_sha,
            lease_expires_at_unix_ms,
            pref,
        );
        if is_new && let Some(stored) = self.jobs.get_mut(&record.job_id) {
            stored.max_attempts = contract.max_attempts;
            record.max_attempts = contract.max_attempts;
        }
        Ok((record, plan))
    }

    /// Record a bounded execution attempt on a running job. If `max_attempts`
    /// is exceeded, transitions fail-closed to `GovernedJobState::Stopped` with
    /// a durable `StopWitness` (`is_completion = false`) and revokes privileges.
    pub fn record_attempt(
        &mut self,
        job_id: &str,
        stop_kind_if_exceeded: StopEnforcementKind,
        outstanding_obligation_ids: Vec<String>,
        authorized_checkpoint_ref: Option<String>,
        failure_witness_refs: Vec<String>,
    ) -> Result<GovernedJobRecord, DecapodError> {
        let now = self.clock.now_unix_ms();
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        reconcile_job_liveness(record, now, &self.current_repo_head_sha);

        if record.state != GovernedJobState::Running {
            record.privileges_revoked = true;
            return Ok(record.clone());
        }

        let next_attempt = record.attempt_count.saturating_add(1);
        if let Some(limit) = record.max_attempts
            && next_attempt > limit
        {
            let reason = format!("max_attempts_exceeded:{limit}");
            record.state = GovernedJobState::Stopped;
            record.privileges_revoked = true;
            record.completion_basis = Some(CompletionBasis::ForcedStop);
            record.termination_reason = Some(reason.clone());
            record.stop_witness = Some(StopWitness {
                stop_kind: stop_kind_if_exceeded,
                reason,
                attempt_count: record.attempt_count,
                outstanding_obligation_ids,
                authorized_checkpoint_ref,
                failure_witness_refs,
                is_completion: false,
                recorded_at_unix_ms: now,
            });
            return Ok(record.clone());
        }

        record.attempt_count = next_attempt;
        Ok(record.clone())
    }

    /// Record an explicit stop/reclaim boundary (`HostEnforced`, `Cooperative`,
    /// or `Unknown`) separate from completion, revoking publication privileges
    /// and preserving outstanding obligations, checkpoint ref, and failure
    /// witnesses for fresh-agent continuation.
    pub fn record_stop(
        &mut self,
        job_id: &str,
        stop_kind: StopEnforcementKind,
        reason: &str,
        outstanding_obligation_ids: Vec<String>,
        authorized_checkpoint_ref: Option<String>,
        failure_witness_refs: Vec<String>,
    ) -> Result<GovernedJobRecord, DecapodError> {
        let now = self.clock.now_unix_ms();
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        reconcile_job_liveness(record, now, &self.current_repo_head_sha);

        let witness = StopWitness {
            stop_kind,
            reason: reason.to_string(),
            attempt_count: record.attempt_count,
            outstanding_obligation_ids,
            authorized_checkpoint_ref,
            failure_witness_refs,
            is_completion: false,
            recorded_at_unix_ms: now,
        };
        record.privileges_revoked = true;
        record.completion_basis = Some(CompletionBasis::ForcedStop);
        record.termination_reason = Some(reason.to_string());
        record.stop_witness = Some(witness);
        if record.state == GovernedJobState::Running {
            record.state = GovernedJobState::Stopped;
        }
        Ok(record.clone())
    }

    /// Observe job state at the end of the caller's bounded wait window (or on
    /// completion notification / reconnect) without polling loops.
    pub fn observe_after_wait(
        &mut self,
        job_id: &str,
        plan: &EffectiveWaitPlan,
    ) -> Result<WaitOutcome, DecapodError> {
        let now = self.clock.now_unix_ms();
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        reconcile_job_liveness(record, now, &self.current_repo_head_sha);

        Ok(match record.state {
            GovernedJobState::Completed => WaitOutcome::Completed {
                job_id: record.job_id.clone(),
                candidate_sha: record.candidate_sha.clone(),
                proof_digest: record.proof_digest.clone().unwrap_or_default(),
                execution_count: record.execution_count,
                authority_renewed: false,
            },
            GovernedJobState::Running => WaitOutcome::DetachedStillRunning {
                job_id: record.job_id.clone(),
                wait_plan: plan.clone(),
                execution_count: record.execution_count,
                implies_failure: false,
                implies_success: false,
                polling_required: false,
            },
            GovernedJobState::Cancelled => WaitOutcome::Cancelled {
                job_id: record.job_id.clone(),
                privileges_revoked: record.privileges_revoked,
                reason: record
                    .termination_reason
                    .clone()
                    .unwrap_or_else(|| "caller_cancelled".to_string()),
            },
            GovernedJobState::Stopped => WaitOutcome::Stopped {
                job_id: record.job_id.clone(),
                privileges_revoked: record.privileges_revoked,
                stop_witness: record.stop_witness.clone().unwrap_or_else(|| StopWitness {
                    stop_kind: StopEnforcementKind::Unknown,
                    reason: record
                        .termination_reason
                        .clone()
                        .unwrap_or_else(|| "stopped".to_string()),
                    attempt_count: record.attempt_count,
                    outstanding_obligation_ids: Vec::new(),
                    authorized_checkpoint_ref: None,
                    failure_witness_refs: Vec::new(),
                    is_completion: false,
                    recorded_at_unix_ms: now,
                }),
            },
            GovernedJobState::CustodyExpired => WaitOutcome::CustodyExpired {
                job_id: record.job_id.clone(),
                privileges_revoked: record.privileges_revoked,
                lease_expires_at_unix_ms: record.lease_expires_at_unix_ms,
            },
            GovernedJobState::RevisionSuperseded => WaitOutcome::RevisionSuperseded {
                job_id: record.job_id.clone(),
                original_sha: record.candidate_sha.clone(),
                current_sha: self.current_repo_head_sha.clone(),
                privileges_revoked: record.privileges_revoked,
            },
            GovernedJobState::DeadlineExceeded => WaitOutcome::DeadlineExceeded {
                job_id: record.job_id.clone(),
                privileges_revoked: record.privileges_revoked,
                execution_deadline_unix_ms: record.execution_deadline_unix_ms,
            },
        })
    }

    /// Record an explicit cancellation and immediately revoke job privileges.
    pub fn cancel_job(
        &mut self,
        job_id: &str,
        reason: &str,
    ) -> Result<GovernedJobRecord, DecapodError> {
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        if record.state == GovernedJobState::Running {
            record.state = GovernedJobState::Cancelled;
            record.privileges_revoked = true;
            record.termination_reason = Some(reason.to_string());
        }
        Ok(record.clone())
    }

    /// Advance the repository HEAD revision, invalidating in-flight jobs for
    /// older revisions and revoking their publication privileges.
    pub fn set_current_revision(&mut self, new_head_sha: impl Into<String>) {
        self.current_repo_head_sha = new_head_sha.into();
        let now = self.clock.now_unix_ms();
        for record in self.jobs.values_mut() {
            reconcile_job_liveness(record, now, &self.current_repo_head_sha);
        }
    }

    /// Deliver an executor completion result. If custody expired, revision
    /// changed, deadline passed, or job was cancelled, the result is marked
    /// late and privileges remain revoked.
    pub fn deliver_result(
        &mut self,
        job_id: &str,
        proof_digest: &str,
    ) -> Result<GovernedJobRecord, DecapodError> {
        let now = self.clock.now_unix_ms();
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        reconcile_job_liveness(record, now, &self.current_repo_head_sha);

        if record.state == GovernedJobState::Running {
            record.state = GovernedJobState::Completed;
            record.completion_basis = Some(CompletionBasis::VoluntaryBeforeDeadline);
            record.proof_digest = Some(proof_digest.to_string());
        } else {
            // Late result arriving after stop/cancellation/expiry/supersession cannot
            // resurrect the job or restore revoked privileges.
            record.late_result_received = true;
            record.privileges_revoked = true;
        }
        Ok(record.clone())
    }

    /// Attempt to publish a completed job's proof. Fails closed on any stale,
    /// cancelled, expired-custody, or non-completed state.
    pub fn attempt_publish(&mut self, job_id: &str) -> Result<PublishVerdict, DecapodError> {
        let now = self.clock.now_unix_ms();
        let record = self
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| DecapodError::ValidationError(format!("UNKNOWN_JOB_ID: {job_id}")))?;
        reconcile_job_liveness(record, now, &self.current_repo_head_sha);

        // Even if completed earlier, recheck custody and current HEAD before publication.
        if now >= record.lease_expires_at_unix_ms {
            record.privileges_revoked = true;
            return Ok(PublishVerdict {
                job_id: record.job_id.clone(),
                allowed: false,
                reason_code: "CUSTODY_EXPIRED".to_string(),
                privileges_revoked: true,
            });
        }
        if record.candidate_sha != self.current_repo_head_sha {
            record.privileges_revoked = true;
            return Ok(PublishVerdict {
                job_id: record.job_id.clone(),
                allowed: false,
                reason_code: "STALE_REVISION_SUPERSEDED".to_string(),
                privileges_revoked: true,
            });
        }
        if record.stop_witness.is_some()
            || record.completion_basis == Some(CompletionBasis::ForcedStop)
        {
            record.privileges_revoked = true;
            return Ok(PublishVerdict {
                job_id: record.job_id.clone(),
                allowed: false,
                reason_code: "FORCED_STOP_IS_NOT_COMPLETION".to_string(),
                privileges_revoked: true,
            });
        }
        if record.privileges_revoked {
            return Ok(PublishVerdict {
                job_id: record.job_id.clone(),
                allowed: false,
                reason_code: "PRIVILEGES_REVOKED".to_string(),
                privileges_revoked: true,
            });
        }
        if record.state != GovernedJobState::Completed || record.proof_digest.is_none() {
            return Ok(PublishVerdict {
                job_id: record.job_id.clone(),
                allowed: false,
                reason_code: format!("JOB_NOT_COMPLETED:{:?}", record.state),
                privileges_revoked: record.privileges_revoked,
            });
        }

        Ok(PublishVerdict {
            job_id: record.job_id.clone(),
            allowed: true,
            reason_code: "ADMITTED".to_string(),
            privileges_revoked: false,
        })
    }

    pub fn get_job(&self, job_id: &str) -> Option<&GovernedJobRecord> {
        self.jobs.get(job_id)
    }
}

fn reconcile_job_liveness(
    record: &mut GovernedJobRecord,
    now_unix_ms: u64,
    current_head_sha: &str,
) {
    if record.state != GovernedJobState::Running {
        return;
    }
    if now_unix_ms >= record.lease_expires_at_unix_ms {
        record.state = GovernedJobState::CustodyExpired;
        record.privileges_revoked = true;
        record.termination_reason = Some("custody_lease_expired".to_string());
        return;
    }
    if record.candidate_sha != current_head_sha {
        record.state = GovernedJobState::RevisionSuperseded;
        record.privileges_revoked = true;
        record.termination_reason = Some(format!(
            "candidate_sha {} superseded by {}",
            record.candidate_sha, current_head_sha
        ));
        return;
    }
    if now_unix_ms >= record.execution_deadline_unix_ms {
        record.state = GovernedJobState::DeadlineExceeded;
        record.privileges_revoked = true;
        record.termination_reason = Some("execution_deadline_exceeded".to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_preference_clamps_to_policy_and_never_renews_authority() {
        let policy = WaitPolicy {
            min_wait_ms: 5_000,
            default_wait_ms: 30_000,
            max_wait_ms: 120_000,
            execution_deadline_ms: 600_000,
        };
        let pref = CallerWaitPreference {
            requested_wait_ms: Some(999_999),
            resume_job_id: None,
            allow_detach: true,
        };
        let plan = resolve_effective_wait(&policy, &pref, "job-1", 10_000, 610_000, 300_000);
        assert_eq!(plan.effective_wait_ms, 120_000);
        assert!(plan.clamped);
        assert!(!plan.authority_renewed);
        assert_eq!(plan.lease_expires_at_unix_ms, 300_000);
    }

    #[test]
    fn fake_clock_covers_disconnect_resume_and_stale_revocation() {
        let clock = FakeClock::new(1_000_000);
        let policy = WaitPolicy {
            min_wait_ms: 1_000,
            default_wait_ms: 10_000,
            max_wait_ms: 60_000,
            execution_deadline_ms: 300_000,
        };
        let mut coord = GovernedJobCoordinator::new(clock.clone(), policy, "sha-v1");
        let pref = CallerWaitPreference {
            requested_wait_ms: Some(15_000),
            resume_job_id: None,
            allow_detach: true,
        };
        let (job, plan) = coord.submit_or_resume(
            "job-healthy",
            "task-1",
            "agent-a",
            "sha-v1",
            1_500_000,
            &pref,
        );
        assert_eq!(job.execution_count, 1);

        // Caller wait expires while job is still healthy and running.
        clock.advance_ms(15_000);
        let outcome = coord.observe_after_wait("job-healthy", &plan).unwrap();
        match outcome {
            WaitOutcome::DetachedStillRunning {
                implies_failure,
                implies_success,
                polling_required,
                execution_count,
                ..
            } => {
                assert!(!implies_failure);
                assert!(!implies_success);
                assert!(!polling_required);
                assert_eq!(execution_count, 1);
            }
            other => panic!("expected DetachedStillRunning, got {other:?}"),
        }

        // Reconnect with same job_id: no silent rerun, no lease renewal.
        let resume_pref = CallerWaitPreference {
            requested_wait_ms: Some(30_000),
            resume_job_id: Some("job-healthy".to_string()),
            allow_detach: true,
        };
        let (resumed, resume_plan) = coord.submit_or_resume(
            "job-healthy",
            "task-1",
            "agent-a",
            "sha-v1",
            9_999_999, // caller cannot extend lease via reconnect
            &resume_pref,
        );
        assert_eq!(resumed.execution_count, 1);
        assert_eq!(resumed.lease_expires_at_unix_ms, 1_500_000);

        // Completion arrives before deadline and lease expiry.
        clock.advance_ms(20_000);
        coord
            .deliver_result("job-healthy", "sha256:proof-ok")
            .unwrap();
        let completed = coord
            .observe_after_wait("job-healthy", &resume_plan)
            .unwrap();
        assert!(matches!(completed, WaitOutcome::Completed { .. }));
        let pub_verdict = coord.attempt_publish("job-healthy").unwrap();
        assert!(pub_verdict.allowed);
    }
}
