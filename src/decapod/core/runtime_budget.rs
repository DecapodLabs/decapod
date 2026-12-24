//! Compact runtime time, deadline, lease-margin, and resource budget
//! observability piggybacked on existing structured responses
//! (`DecapodLabs/decapod#2615`, complementing `#2613`).
//!
//! Hard invariants:
//! - Piggybacks on existing structured responses or on-demand status with zero
//!   extra model calls, zero network requests, zero mandatory telemetry, and
//!   zero private content export.
//! - Every counter identifies `source`, `units`, `scope`, and `is_estimate`.
//! - Missing counters remain explicitly `unknown` (never fabricated as zero).
//! - Conflicting clocks (wall vs monotonic skew) are flagged and never extend
//!   remaining deadlines or lease margins (conservative minimum is enforced).
//! - Retries are deduplicated by `attempt_id` and concurrent tasks are scoped
//!   independently to prevent double counting.
//! - Agent-provided readings can NEVER expand an enforced limit or authorize
//!   publication.

use crate::core::governed_wait::StopEnforcementKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const RUNTIME_BUDGET_SCHEMA: &str = "decapod.runtime-budget.v1";

/// Provenance metadata attached to every numeric budget/counter reading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CounterProvenance {
    /// Origin of the reading (e.g. `kernel_monotonic`, `lease_ledger`, `host_provider`).
    pub source: String,
    /// Measurement units (e.g. `ms`, `bytes`, `tokens`, `micros_usd`).
    pub units: String,
    /// Scope of the reading (e.g. `invocation`, `task`, `lease`).
    pub scope: String,
    /// Whether this reading is an estimate rather than an exact kernel/host measurement.
    pub is_estimate: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricReading {
    pub value: u64,
    pub provenance: CounterProvenance,
}

/// Optional counter that stays explicitly `Unknown` when not reliably supplied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OptionalCounter {
    Known(MetricReading),
    Unknown { reason: String },
}

impl OptionalCounter {
    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown {
            reason: reason.into(),
        }
    }

    pub fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }
}

/// Enforced kernel/policy resource limits surfaced alongside runtime counters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLimitSnapshot {
    pub max_wall_time_ms: u64,
    pub max_output_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_touch_budget: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_micros_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
}

/// Typed host-reported resource-limit receipt (`DecapodLabs/decapod#2589`).
///
/// Carries enforcement provenance and limit measurements without implementing
/// provider billing or agent-controlled budget expansion. Invariant:
/// `is_completion` is ALWAYS `false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostResourceLimitReceipt {
    pub enforcement_kind: StopEnforcementKind,
    pub source: String,
    pub limit_kind: String,
    pub observed_value: u64,
    pub limit_value: u64,
    /// Invariant: hitting a host resource limit is never completion (`false`).
    pub is_completion: bool,
}

impl HostResourceLimitReceipt {
    pub fn new(
        enforcement_kind: StopEnforcementKind,
        source: impl Into<String>,
        limit_kind: impl Into<String>,
        observed_value: u64,
        limit_value: u64,
    ) -> Self {
        Self {
            enforcement_kind,
            source: source.into(),
            limit_kind: limit_kind.into(),
            observed_value,
            limit_value,
            is_completion: false,
        }
    }

    pub fn is_exceeded(&self) -> bool {
        self.observed_value >= self.limit_value
    }
}

/// Compact runtime budget envelope piggybacked on existing structured responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeBudgetSnapshot {
    pub schema: String,
    pub task_id: String,
    pub elapsed_ms: MetricReading,
    pub effective_remaining_deadline_ms: MetricReading,
    pub lease_margin_ms: MetricReading,
    pub resource_limits: ResourceLimitSnapshot,
    pub context_usage_tokens: OptionalCounter,
    pub cached_tokens: OptionalCounter,
    pub uncached_tokens: OptionalCounter,
    pub cost_micros_usd: OptionalCounter,
    pub clock_skew_detected: bool,
    pub exhausted: bool,
    pub deduplicated_retries: u32,
    #[serde(default)]
    pub attempts_observed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_limit_receipt: Option<HostResourceLimitReceipt>,
}

impl RuntimeBudgetSnapshot {
    /// Attach observed attempt count, marking the snapshot exhausted when
    /// `resource_limits.max_attempts` is reached or exceeded.
    pub fn with_attempts_observed(mut self, attempts: u32) -> Self {
        self.attempts_observed = attempts;
        if self
            .resource_limits
            .max_attempts
            .is_some_and(|max| attempts >= max)
        {
            self.exhausted = true;
        }
        self
    }

    /// Attach a typed host resource-limit receipt (forcing `is_completion = false`)
    /// and marking the snapshot exhausted when the host limit is reached or exceeded.
    pub fn with_host_limit_receipt(mut self, mut receipt: HostResourceLimitReceipt) -> Self {
        receipt.is_completion = false;
        if receipt.is_exceeded() {
            self.exhausted = true;
        }
        self.host_limit_receipt = Some(receipt);
        self
    }
}

/// Reliably supplied host/provider token & cost counters (all fields optional).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostUsageInput {
    pub source: String,
    pub is_estimate: bool,
    pub context_usage_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
    pub cost_micros_usd: Option<u64>,
}

/// Attempt-scoped counter entry for idempotent retry deduplication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptUsageRecord {
    pub task_id: String,
    pub attempt_id: String,
    pub cached_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
    pub cost_micros_usd: Option<u64>,
}

/// Per-task idempotent usage accumulator avoiding double counting on retries
/// and isolating concurrent tasks.
#[derive(Debug, Default)]
pub struct TaskBudgetAccumulator {
    seen_attempts: BTreeSet<(String, String)>,
    pub deduplicated_retries: u32,
    pub cached_tokens: Option<u64>,
    pub uncached_tokens: Option<u64>,
    pub cost_micros_usd: Option<u64>,
}

impl TaskBudgetAccumulator {
    pub fn record_attempt(&mut self, rec: AttemptUsageRecord) -> bool {
        let key = (rec.task_id, rec.attempt_id);
        if !self.seen_attempts.insert(key) {
            self.deduplicated_retries = self.deduplicated_retries.saturating_add(1);
            return false;
        }
        if let Some(v) = rec.cached_tokens {
            self.cached_tokens = Some(self.cached_tokens.unwrap_or(0).saturating_add(v));
        }
        if let Some(v) = rec.uncached_tokens {
            self.uncached_tokens = Some(self.uncached_tokens.unwrap_or(0).saturating_add(v));
        }
        if let Some(v) = rec.cost_micros_usd {
            self.cost_micros_usd = Some(self.cost_micros_usd.unwrap_or(0).saturating_add(v));
        }
        true
    }
}

/// Inputs from kernel monotonic + wall clock + lease ledger for building a
/// compact `RuntimeBudgetSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelClockInputs {
    pub task_id: String,
    pub monotonic_elapsed_ms: u64,
    pub wall_started_unix_ms: u64,
    pub wall_now_unix_ms: u64,
    pub execution_deadline_unix_ms: u64,
    pub lease_expires_at_unix_ms: u64,
    pub limits: ResourceLimitSnapshot,
    pub host_usage: Option<HostUsageInput>,
    pub deduplicated_retries: u32,
}

/// Build a compact `RuntimeBudgetSnapshot` from kernel + optional reliable host counters.
///
/// If wall clock and monotonic clock disagree (e.g. backward wall-clock jump or
/// forward skew > 5s), `clock_skew_detected` is set true and the conservative
/// (smaller) remaining deadline / lease margin is surfaced.
pub fn build_runtime_budget_snapshot(input: &KernelClockInputs) -> RuntimeBudgetSnapshot {
    let wall_elapsed = input
        .wall_now_unix_ms
        .saturating_sub(input.wall_started_unix_ms);
    let wall_went_backwards = input.wall_now_unix_ms < input.wall_started_unix_ms;
    let drift = wall_elapsed.abs_diff(input.monotonic_elapsed_ms);
    let clock_skew_detected = wall_went_backwards || drift > 5_000;

    // Conservative elapsed: never let a backward wall clock shrink elapsed time.
    let conservative_elapsed_ms = input.monotonic_elapsed_ms.max(wall_elapsed);

    // Remaining deadline: conservative minimum of wall-based and monotonic-based remaining.
    let wall_remaining_deadline = input
        .execution_deadline_unix_ms
        .saturating_sub(input.wall_now_unix_ms);
    let mono_remaining_deadline = input
        .limits
        .max_wall_time_ms
        .saturating_sub(conservative_elapsed_ms);
    let effective_remaining_deadline_ms = wall_remaining_deadline.min(mono_remaining_deadline);

    // Lease margin: conservative minimum of wall-based and monotonic-adjusted lease remaining.
    let initial_lease_span = input
        .lease_expires_at_unix_ms
        .saturating_sub(input.wall_started_unix_ms);
    let mono_lease_margin = initial_lease_span.saturating_sub(conservative_elapsed_ms);
    let wall_lease_margin = input
        .lease_expires_at_unix_ms
        .saturating_sub(input.wall_now_unix_ms);
    let lease_margin_ms = wall_lease_margin.min(mono_lease_margin);

    let (context_usage_tokens, cached_tokens, uncached_tokens, cost_micros_usd) =
        match &input.host_usage {
            Some(host) if !host.source.trim().is_empty() => {
                let make = |val: Option<u64>, units: &str| match val {
                    Some(v) => OptionalCounter::Known(MetricReading {
                        value: v,
                        provenance: CounterProvenance {
                            source: host.source.clone(),
                            units: units.to_string(),
                            scope: "task".to_string(),
                            is_estimate: host.is_estimate,
                        },
                    }),
                    None => OptionalCounter::unknown("not_supplied_by_host"),
                };
                (
                    make(host.context_usage_tokens, "tokens"),
                    make(host.cached_tokens, "tokens"),
                    make(host.uncached_tokens, "tokens"),
                    make(host.cost_micros_usd, "micros_usd"),
                )
            }
            _ => (
                OptionalCounter::unknown("host_counter_unavailable"),
                OptionalCounter::unknown("host_counter_unavailable"),
                OptionalCounter::unknown("host_counter_unavailable"),
                OptionalCounter::unknown("host_counter_unavailable"),
            ),
        };

    let cost_exhausted = match (&cost_micros_usd, input.limits.max_cost_micros_usd) {
        (OptionalCounter::Known(reading), Some(max_cost)) => reading.value >= max_cost,
        _ => false,
    };
    let exhausted = effective_remaining_deadline_ms == 0 || lease_margin_ms == 0 || cost_exhausted;

    RuntimeBudgetSnapshot {
        schema: RUNTIME_BUDGET_SCHEMA.to_string(),
        task_id: input.task_id.clone(),
        elapsed_ms: MetricReading {
            value: conservative_elapsed_ms,
            provenance: CounterProvenance {
                source: "kernel_monotonic".to_string(),
                units: "ms".to_string(),
                scope: "task".to_string(),
                is_estimate: false,
            },
        },
        effective_remaining_deadline_ms: MetricReading {
            value: effective_remaining_deadline_ms,
            provenance: CounterProvenance {
                source: "kernel_deadline_policy".to_string(),
                units: "ms".to_string(),
                scope: "task".to_string(),
                is_estimate: false,
            },
        },
        lease_margin_ms: MetricReading {
            value: lease_margin_ms,
            provenance: CounterProvenance {
                source: "lease_ledger".to_string(),
                units: "ms".to_string(),
                scope: "lease".to_string(),
                is_estimate: false,
            },
        },
        resource_limits: input.limits.clone(),
        context_usage_tokens,
        cached_tokens,
        uncached_tokens,
        cost_micros_usd,
        clock_skew_detected,
        exhausted,
        deduplicated_retries: input.deduplicated_retries,
        attempts_observed: 0,
        host_limit_receipt: None,
    }
}

/// Verdict from enforcing kernel budget limits against any optional
/// agent-provided reading. Agent-provided readings can NEVER expand an
/// enforced limit or authorize publication.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetEnforcementVerdict {
    pub allowed_to_continue: bool,
    pub publication_authorized: bool,
    pub agent_override_rejected: bool,
    pub reason_code: String,
    /// Invariant: budget enforcement verdicts are NEVER completion (`false`).
    pub is_completion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_limit_receipt: Option<HostResourceLimitReceipt>,
}

pub fn enforce_budget_limit(
    kernel_snapshot: &RuntimeBudgetSnapshot,
    agent_claimed_snapshot: Option<&RuntimeBudgetSnapshot>,
) -> BudgetEnforcementVerdict {
    enforce_budget_limit_with_receipt(
        kernel_snapshot,
        agent_claimed_snapshot,
        kernel_snapshot.host_limit_receipt.as_ref(),
    )
}

pub fn enforce_budget_limit_with_receipt(
    kernel_snapshot: &RuntimeBudgetSnapshot,
    agent_claimed_snapshot: Option<&RuntimeBudgetSnapshot>,
    receipt: Option<&HostResourceLimitReceipt>,
) -> BudgetEnforcementVerdict {
    let effective_receipt = receipt
        .or(kernel_snapshot.host_limit_receipt.as_ref())
        .map(|r| {
            let mut sanitized = r.clone();
            sanitized.is_completion = false;
            sanitized
        });

    let receipt_exceeded = effective_receipt
        .as_ref()
        .is_some_and(HostResourceLimitReceipt::is_exceeded);
    let attempts_exhausted = kernel_snapshot
        .resource_limits
        .max_attempts
        .is_some_and(|max| kernel_snapshot.attempts_observed >= max);
    let effective_exhausted = kernel_snapshot.exhausted || receipt_exceeded || attempts_exhausted;

    let agent_tried_expansion = agent_claimed_snapshot.is_some_and(|claimed| {
        claimed.effective_remaining_deadline_ms.value
            > kernel_snapshot.effective_remaining_deadline_ms.value
            || claimed.lease_margin_ms.value > kernel_snapshot.lease_margin_ms.value
            || claimed.resource_limits.max_wall_time_ms
                > kernel_snapshot.resource_limits.max_wall_time_ms
            || match (
                claimed.resource_limits.max_attempts,
                kernel_snapshot.resource_limits.max_attempts,
            ) {
                (Some(c), Some(k)) => c > k,
                (None, Some(_)) => true,
                _ => false,
            }
            || claimed.attempts_observed < kernel_snapshot.attempts_observed
            || (!claimed.exhausted && effective_exhausted)
            || (claimed.host_limit_receipt.is_none() && effective_receipt.is_some())
    });

    if effective_exhausted {
        return BudgetEnforcementVerdict {
            allowed_to_continue: false,
            publication_authorized: false,
            agent_override_rejected: agent_tried_expansion,
            reason_code: if receipt_exceeded {
                "HOST_RESOURCE_LIMIT_EXCEEDED".to_string()
            } else if attempts_exhausted {
                "ATTEMPT_BUDGET_EXHAUSTED".to_string()
            } else if kernel_snapshot.lease_margin_ms.value == 0 {
                "LEASE_BUDGET_EXHAUSTED".to_string()
            } else if kernel_snapshot.effective_remaining_deadline_ms.value == 0 {
                "DEADLINE_BUDGET_EXHAUSTED".to_string()
            } else {
                "COST_BUDGET_EXHAUSTED".to_string()
            },
            is_completion: false,
            host_limit_receipt: effective_receipt,
        };
    }

    // Even when budget is healthy, budget telemetry NEVER authorizes publication by itself.
    BudgetEnforcementVerdict {
        allowed_to_continue: true,
        publication_authorized: false,
        agent_override_rejected: agent_tried_expansion,
        reason_code: "WITHIN_BUDGET_PROOF_STILL_REQUIRED".to_string(),
        is_completion: false,
        host_limit_receipt: effective_receipt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_host_counters_remain_unknown_and_conflicting_clocks_stay_conservative() {
        let snap = build_runtime_budget_snapshot(&KernelClockInputs {
            task_id: "t-1".to_string(),
            monotonic_elapsed_ms: 40_000,
            wall_started_unix_ms: 1_000_000,
            wall_now_unix_ms: 990_000, // wall clock jumped backwards!
            execution_deadline_unix_ms: 1_100_000,
            lease_expires_at_unix_ms: 1_200_000,
            limits: ResourceLimitSnapshot {
                max_wall_time_ms: 100_000,
                max_output_bytes: 65_536,
                max_memory_bytes: None,
                file_touch_budget: Some(10),
                max_cost_micros_usd: None,
                max_attempts: None,
            },
            host_usage: None,
            deduplicated_retries: 0,
        });
        assert!(snap.clock_skew_detected);
        assert_eq!(snap.elapsed_ms.value, 40_000);
        assert_eq!(snap.effective_remaining_deadline_ms.value, 60_000);
        assert_eq!(snap.lease_margin_ms.value, 160_000);
        assert!(!snap.context_usage_tokens.is_known());
        assert!(!snap.cached_tokens.is_known());
        assert!(!snap.uncached_tokens.is_known());
        assert!(!snap.cost_micros_usd.is_known());
    }

    #[test]
    fn agent_provided_readings_cannot_expand_enforced_limits_or_authorize_publication() {
        let kernel = build_runtime_budget_snapshot(&KernelClockInputs {
            task_id: "t-2".to_string(),
            monotonic_elapsed_ms: 120_000,
            wall_started_unix_ms: 1_000_000,
            wall_now_unix_ms: 1_120_000,
            execution_deadline_unix_ms: 1_100_000,
            lease_expires_at_unix_ms: 1_200_000,
            limits: ResourceLimitSnapshot {
                max_wall_time_ms: 100_000,
                max_output_bytes: 65_536,
                max_memory_bytes: None,
                file_touch_budget: None,
                max_cost_micros_usd: None,
                max_attempts: None,
            },
            host_usage: None,
            deduplicated_retries: 0,
        });
        assert!(kernel.exhausted);

        let mut spoofed = kernel.clone();
        spoofed.exhausted = false;
        spoofed.effective_remaining_deadline_ms.value = 999_999;

        let verdict = enforce_budget_limit(&kernel, Some(&spoofed));
        assert!(!verdict.allowed_to_continue);
        assert!(!verdict.publication_authorized);
        assert!(verdict.agent_override_rejected);
    }
}
