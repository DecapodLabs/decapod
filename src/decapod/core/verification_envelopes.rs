//! Verification depth envelopes (flakiness, mutation/fuzz, hardware-pinned
//! performance, and 5-state chaos/DR freshness) plus content-addressed AI/ML
//! artifact lineage gates (#2452).
//!
//! Architectural invariants:
//! - **Exact-integer arithmetic only**: all rates, confidence intervals, and
//!   regression deltas use `u64`/`u128` basis points (`0..=10_000`) with
//!   deterministic integer square root (`isqrt`) — zero floating-point drift.
//! - **Anti-masking**: any retry-pass MUST emit `flaky_pass_on_retry` and is
//!   never overwritten as a clean pass.
//! - **5-state non-collapsing freshness**: `Verified | Stale | Failing |
//!   Unobserved | NotApplicable` never fabricate green when unexecuted or stale.
//! - **AI/ML lineage custody**: anchors weights, prompts, datasets, vector
//!   indexes, agent workflows, and eval cohorts to immutable commit SHAs and
//!   SHA-256 digests, refuses mutable floating tags (`"latest"`), detects stale
//!   vector indexes, forbids silent model routing (`silent_model_routing: false`)
//!   and auto-promotion (`auto_promotion_enabled: false`), and keeps
//!   LLM-as-judge / probabilistic evaluations strictly
//!   `KnowledgeStatus::InferredHypothesized` (non-authoritative; cannot alone
//!   grant `VERIFIED` readiness).
//! - **Strict orthogonality**: standalone envelope/lineage evaluations never
//!   grant publication or release readiness (`grants_readiness: false`).

use crate::core::epistemic_claims::KnowledgeStatus;
use crate::core::model_assets;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Canonical composite verification depth envelope schema (#2452).
pub const VERIFICATION_ENVELOPE_SCHEMA: &str = "decapod.verification-envelope.v1";
/// Flakiness receipt schema family.
pub const VERIFY_ENVELOPE_FLAKINESS_SCHEMA: &str = "verify_envelope.flakiness.v1";
/// Mutation & fuzz depth receipt schema family.
pub const VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA: &str = "verify_envelope.mutation_fuzz.v1";
/// Hardware-pinned statistical performance receipt schema family.
pub const VERIFY_ENVELOPE_PERF_SCHEMA: &str = "verify_envelope.perf.v1";
/// 5-state non-collapsing chaos / DR freshness receipt schema family.
pub const VERIFY_ENVELOPE_CHAOS_DR_SCHEMA: &str = "verify_envelope.chaos_dr.v1";
/// Content-addressed AI/ML artifact lineage schema (#2452).
pub const AI_LINEAGE_SCHEMA: &str = "decapod.ai-lineage.v1";

const BPS_SCALE: u128 = 10_000;
/// z^2 for 95% Wilson score interval (z = 1.96 => z^2 = 3.8416 = 38416 / 10000).
const WILSON_Z2_SCALED: u128 = 38_416;

const FORBIDDEN_MUTABLE_TAGS: &[&str] = &[
    "latest", "main", "master", "head", "canary", "nightly", "floating", "unpinned", "current",
    "default", "rolling", "edge",
];

/// Non-collapsing 5-state verification and chaos/DR freshness taxonomy.
///
/// Unobserved and stale states are NEVER collapsed into `Verified`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChaosDrFreshness {
    Verified,
    Stale,
    Failing,
    Unobserved,
    NotApplicable,
}

impl ChaosDrFreshness {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Stale => "stale",
            Self::Failing => "failing",
            Self::Unobserved => "unobserved",
            Self::NotApplicable => "not_applicable",
        }
    }

    /// Canonical non-collapsing DR freshness label aligning with the 5-state
    /// specification (`verified_current`, `verified_stale_revision`,
    /// `verified_stale_ttl`, `failed_counterexample`, `unexecuted`,
    /// `not_applicable`).
    pub fn canonical_dr_label(self, stale_reason: Option<StaleReason>) -> &'static str {
        match self {
            Self::Verified => "verified_current",
            Self::Stale => match stale_reason {
                Some(StaleReason::RevisionDrift) => "verified_stale_revision",
                Some(StaleReason::TtlExpired) | None => "verified_stale_ttl",
            },
            Self::Failing => "failed_counterexample",
            Self::Unobserved => "unexecuted",
            Self::NotApplicable => "not_applicable",
        }
    }

    /// Severity rank for conservative aggregation (`Failing` dominates `Stale`,
    /// which dominates `Unobserved`, which dominates `Verified`, which dominates
    /// `NotApplicable`).
    fn worst_rank(self) -> u8 {
        match self {
            Self::NotApplicable => 0,
            Self::Verified => 1,
            Self::Unobserved => 2,
            Self::Stale => 3,
            Self::Failing => 4,
        }
    }

    pub fn combine_conservative(self, other: Self) -> Self {
        if other.worst_rank() > self.worst_rank() {
            other
        } else {
            self
        }
    }
}

/// Specific cause when freshness is [`ChaosDrFreshness::Stale`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StaleReason {
    RevisionDrift,
    TtlExpired,
}

/// Machine-readable violation emitted during envelope or AI lineage evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationViolation {
    pub code: String,
    pub family: String,
    pub message: String,
}

/// Test run outcome enforcing retry anti-masking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestRunOutcome {
    CleanPass,
    FlakyPassOnRetry,
    DeterministicFailure,
    Unobserved,
}

/// Commit-correlated classification of test failures/flakes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlakeClassification {
    WithinBudget,
    DeterministicRegression,
    EnvironmentalFlake,
    InsufficientSample,
}

/// Flakiness receipt (`verify_envelope.flakiness.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakinessReceipt {
    #[serde(default = "default_flakiness_schema")]
    pub schema_version: String,
    pub test_id: String,
    pub commit_sha: String,
    pub total_runs: u64,
    pub first_attempt_passes: u64,
    pub retry_passes: u64,
    pub failures: u64,
    /// Maximum tolerated flake+failure rate in basis points (`0..=10_000`).
    pub max_flake_rate_bps: u32,
    /// Optional base-commit sample count for commit-correlation classification.
    #[serde(default)]
    pub base_total_runs: u64,
    /// Optional base-commit failure+retry count for commit-correlation.
    #[serde(default)]
    pub base_flake_or_fail_runs: u64,
    /// Caller-reported claim of clean pass. If `true` when `retry_passes > 0`,
    /// anti-masking rejects the overwrite and forces `FlakyPassOnRetry`.
    #[serde(default)]
    pub claimed_clean_pass: bool,
}

fn default_flakiness_schema() -> String {
    VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string()
}

/// Deterministic evaluation of a [`FlakinessReceipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakinessEvaluation {
    pub schema_version: String,
    pub test_id: String,
    pub status: ChaosDrFreshness,
    pub outcome: TestRunOutcome,
    pub classification: FlakeClassification,
    pub observed_flake_rate_bps: Option<u32>,
    pub wilson_lower_bps: Option<u32>,
    pub wilson_upper_bps: Option<u32>,
    pub anti_masking_triggered: bool,
    pub violations: Vec<VerificationViolation>,
}

/// Exact integer square root (`floor(sqrt(n))`) over `u128`.
fn isqrt_u128(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    let mut x0 = 1u128 << ((128 - n.leading_zeros()).div_ceil(2));
    let mut x1 = (x0 + n / x0) >> 1;
    while x1 < x0 {
        x0 = x1;
        x1 = (x0 + n / x0) >> 1;
    }
    x0
}

/// Compute exact-integer 95% Wilson score interval `(lower_bps, upper_bps)` in
/// basis points (`0..=10_000`) with zero floating-point arithmetic.
pub fn wilson_interval_95_bps(events: u64, total: u64) -> Option<(u32, u32)> {
    if total == 0 || events > total {
        return None;
    }
    let n = total as u128;
    let k = events as u128;
    // Scale numerator/denominator by BPS_SCALE (10_000).
    // p = k / n, z^2 = WILSON_Z2_SCALED / BPS_SCALE.
    // denom = n * BPS_SCALE + z2_scaled
    // center_bps = ((k * BPS_SCALE + z2_scaled / 2) * BPS_SCALE) / denom
    let denom = n.saturating_mul(BPS_SCALE).saturating_add(WILSON_Z2_SCALED);
    let center_num = k
        .saturating_mul(BPS_SCALE)
        .saturating_add(WILSON_Z2_SCALED / 2);

    // Inside sqrt (scaled by BPS_SCALE^2 so sqrt yields BPS_SCALE units):
    // term1 = z2 * k * (n - k) / n * BPS_SCALE
    // term2 = z2 * z2 / 4
    let term1 = WILSON_Z2_SCALED
        .saturating_mul(k)
        .saturating_mul(n.saturating_sub(k))
        .saturating_mul(BPS_SCALE)
        / n;
    let term2 = WILSON_Z2_SCALED.saturating_mul(WILSON_Z2_SCALED) / 4;
    let radicand = term1.saturating_add(term2);
    let root = isqrt_u128(radicand);

    // Divide after combining center and half-width so endpoints (0/n, n/n) hit exact 0 and 10_000.
    let lower = center_num.saturating_sub(root).saturating_mul(BPS_SCALE) / denom;
    let upper = center_num.saturating_add(root).saturating_mul(BPS_SCALE) / denom;
    Some((lower.min(BPS_SCALE) as u32, upper.min(BPS_SCALE) as u32))
}

/// Evaluate a flakiness receipt enforcing retry anti-masking, exact Wilson 95%
/// CI, and base-vs-candidate commit-correlation classification.
pub fn evaluate_flakiness(receipt: &FlakinessReceipt) -> FlakinessEvaluation {
    let mut violations = Vec::new();
    if receipt.schema_version != VERIFY_ENVELOPE_FLAKINESS_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                VERIFY_ENVELOPE_FLAKINESS_SCHEMA, receipt.schema_version
            ),
        });
    }
    if !model_assets::valid_revision(&receipt.commit_sha) {
        violations.push(VerificationViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "flakiness receipt requires a 40-char lowercase hex commit SHA, got '{}'",
                receipt.commit_sha
            ),
        });
    }
    if receipt.total_runs == 0 {
        return FlakinessEvaluation {
            schema_version: receipt.schema_version.clone(),
            test_id: receipt.test_id.clone(),
            status: if violations.is_empty() {
                ChaosDrFreshness::Unobserved
            } else {
                ChaosDrFreshness::Failing
            },
            outcome: TestRunOutcome::Unobserved,
            classification: FlakeClassification::InsufficientSample,
            observed_flake_rate_bps: None,
            wilson_lower_bps: None,
            wilson_upper_bps: None,
            anti_masking_triggered: false,
            violations,
        };
    }

    let accounted = receipt
        .first_attempt_passes
        .saturating_add(receipt.retry_passes)
        .saturating_add(receipt.failures);
    if accounted != receipt.total_runs {
        violations.push(VerificationViolation {
            code: "INCONSISTENT_RUN_COUNTS".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "first_attempt_passes({}) + retry_passes({}) + failures({}) != total_runs({})",
                receipt.first_attempt_passes,
                receipt.retry_passes,
                receipt.failures,
                receipt.total_runs
            ),
        });
    }

    let anti_masking_triggered = receipt.retry_passes > 0 && receipt.claimed_clean_pass;
    if anti_masking_triggered {
        violations.push(VerificationViolation {
            code: "ANTI_MASKING_RETRY_PASS_OVERWRITE".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "test '{}' had {} retry pass(es); retry-pass MUST emit flaky_pass_on_retry and cannot be overwritten as clean_pass",
                receipt.test_id, receipt.retry_passes
            ),
        });
    }

    // Outcome strictly preserves retry-pass vs deterministic failure vs clean pass.
    let outcome =
        if receipt.failures > 0 && receipt.first_attempt_passes == 0 && receipt.retry_passes == 0 {
            TestRunOutcome::DeterministicFailure
        } else if receipt.retry_passes > 0 {
            TestRunOutcome::FlakyPassOnRetry
        } else if receipt.failures > 0 {
            TestRunOutcome::DeterministicFailure
        } else {
            TestRunOutcome::CleanPass
        };

    let non_clean_events = receipt
        .retry_passes
        .saturating_add(receipt.failures)
        .min(receipt.total_runs);
    let observed_flake_rate_bps =
        ((non_clean_events as u128 * BPS_SCALE) / receipt.total_runs as u128) as u32;
    let wilson = wilson_interval_95_bps(non_clean_events, receipt.total_runs);
    let (wilson_lower_bps, wilson_upper_bps) = match wilson {
        Some((lo, hi)) => (Some(lo), Some(hi)),
        None => (None, None),
    };

    // Commit-correlation classifier:
    // - If candidate fails deterministically (100% failure, zero passes) -> DeterministicRegression
    // - If candidate Wilson lower bound exceeds base Wilson upper bound -> DeterministicRegression
    // - If non-clean events occur but overlap with base flake band -> EnvironmentalFlake
    // - Otherwise WithinBudget.
    let classification = if receipt.failures == receipt.total_runs {
        FlakeClassification::DeterministicRegression
    } else if non_clean_events == 0 {
        FlakeClassification::WithinBudget
    } else if receipt.base_total_runs > 0 {
        let base_events = receipt.base_flake_or_fail_runs.min(receipt.base_total_runs);
        let base_wilson = wilson_interval_95_bps(base_events, receipt.base_total_runs);
        match (wilson, base_wilson) {
            (Some((cand_lo, _)), Some((_, base_hi))) if cand_lo > base_hi => {
                FlakeClassification::DeterministicRegression
            }
            _ => FlakeClassification::EnvironmentalFlake,
        }
    } else if observed_flake_rate_bps > receipt.max_flake_rate_bps {
        FlakeClassification::EnvironmentalFlake
    } else {
        FlakeClassification::WithinBudget
    };

    if observed_flake_rate_bps > receipt.max_flake_rate_bps {
        violations.push(VerificationViolation {
            code: "FLAKINESS_BUDGET_EXCEEDED".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "test '{}' flake/failure rate {} bps exceeds budget {} bps",
                receipt.test_id, observed_flake_rate_bps, receipt.max_flake_rate_bps
            ),
        });
    }
    if classification == FlakeClassification::DeterministicRegression {
        violations.push(VerificationViolation {
            code: "DETERMINISTIC_REGRESSION_DETECTED".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "test '{}' exhibits deterministic commit-correlated regression",
                receipt.test_id
            ),
        });
    }

    let status = if !violations.is_empty() {
        ChaosDrFreshness::Failing
    } else {
        ChaosDrFreshness::Verified
    };

    FlakinessEvaluation {
        schema_version: receipt.schema_version.clone(),
        test_id: receipt.test_id.clone(),
        status,
        outcome,
        classification,
        observed_flake_rate_bps: Some(observed_flake_rate_bps),
        wilson_lower_bps,
        wilson_upper_bps,
        anti_masking_triggered,
        violations,
    }
}

/// Mutation testing & fuzz depth receipt (`verify_envelope.mutation_fuzz.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationFuzzReceipt {
    #[serde(default = "default_mutation_fuzz_schema")]
    pub schema_version: String,
    pub commit_sha: String,
    pub mutants_generated: u64,
    pub mutants_killed: u64,
    pub mutants_survived: u64,
    pub mutants_timed_out: u64,
    /// Minimum required kill rate in basis points (`0..=10_000`).
    pub min_kill_rate_bps: u32,
    pub fuzz_executions: u64,
    pub fuzz_corpus_size: u64,
    pub fuzz_crashes: u64,
    pub min_fuzz_executions: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corpus_digest: Option<String>,
}

fn default_mutation_fuzz_schema() -> String {
    VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA.to_string()
}

/// Deterministic evaluation of a [`MutationFuzzReceipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationFuzzEvaluation {
    pub schema_version: String,
    pub status: ChaosDrFreshness,
    pub kill_rate_bps: Option<u32>,
    pub violations: Vec<VerificationViolation>,
}

/// Evaluate mutation & fuzz depth bounds using exact integer denominators.
pub fn evaluate_mutation_fuzz(receipt: &MutationFuzzReceipt) -> MutationFuzzEvaluation {
    let mut violations = Vec::new();
    if receipt.schema_version != VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA, receipt.schema_version
            ),
        });
    }
    if !model_assets::valid_revision(&receipt.commit_sha) {
        violations.push(VerificationViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "mutation/fuzz receipt requires a 40-char hex commit SHA, got '{}'",
                receipt.commit_sha
            ),
        });
    }

    if receipt.mutants_generated == 0 && receipt.fuzz_executions == 0 {
        return MutationFuzzEvaluation {
            schema_version: receipt.schema_version.clone(),
            status: if violations.is_empty() {
                ChaosDrFreshness::Unobserved
            } else {
                ChaosDrFreshness::Failing
            },
            kill_rate_bps: None,
            violations,
        };
    }

    let kill_rate_bps = if receipt.mutants_generated > 0 {
        let total_accounted = receipt
            .mutants_killed
            .saturating_add(receipt.mutants_survived)
            .saturating_add(receipt.mutants_timed_out);
        if total_accounted > receipt.mutants_generated {
            violations.push(VerificationViolation {
                code: "INCONSISTENT_MUTANT_COUNTS".to_string(),
                family: "mutation_fuzz".to_string(),
                message: format!(
                    "killed+survived+timed_out ({}) exceeds mutants_generated ({})",
                    total_accounted, receipt.mutants_generated
                ),
            });
        }
        let rate = ((receipt.mutants_killed as u128 * BPS_SCALE)
            / receipt.mutants_generated as u128)
            .min(BPS_SCALE) as u32;
        if rate < receipt.min_kill_rate_bps {
            violations.push(VerificationViolation {
                code: "MUTATION_KILL_RATE_BELOW_FLOOR".to_string(),
                family: "mutation_fuzz".to_string(),
                message: format!(
                    "mutation kill rate {} bps is below required floor {} bps",
                    rate, receipt.min_kill_rate_bps
                ),
            });
        }
        Some(rate)
    } else {
        None
    };

    if receipt.fuzz_crashes > 0 {
        violations.push(VerificationViolation {
            code: "FUZZ_CRASH_OBSERVED".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "fuzz campaign observed {} crash(es); zero crashes required",
                receipt.fuzz_crashes
            ),
        });
    }
    if receipt.fuzz_executions < receipt.min_fuzz_executions {
        violations.push(VerificationViolation {
            code: "FUZZ_DEPTH_BELOW_FLOOR".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "fuzz executions {} below required minimum {}",
                receipt.fuzz_executions, receipt.min_fuzz_executions
            ),
        });
    }
    if let Some(digest) = &receipt.corpus_digest
        && !is_valid_sha256_prefixed(digest)
    {
        violations.push(VerificationViolation {
            code: "INVALID_CORPUS_DIGEST".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!("corpus_digest '{}' must be sha256:<64-hex>", digest),
        });
    }

    let status = if !violations.is_empty() {
        ChaosDrFreshness::Failing
    } else {
        ChaosDrFreshness::Verified
    };

    MutationFuzzEvaluation {
        schema_version: receipt.schema_version.clone(),
        status,
        kill_rate_bps,
        violations,
    }
}

/// Hardware execution pin required for statistical performance comparisons.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwarePin {
    pub arch: String,
    pub cpu_model: String,
    pub os: String,
    pub kernel_version: String,
    pub pinned_digest: String,
}

/// Exact-integer performance metrics for a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfMetrics {
    pub p50_latency_us: u64,
    pub p95_latency_us: u64,
    pub p99_latency_us: u64,
    pub rss_kib: u64,
    pub binary_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wasm_bytes: Option<u64>,
    pub query_count: u64,
}

/// Maximum tolerated regression budgets in basis points (`0..=10_000`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfBudget {
    pub max_p50_regression_bps: u32,
    pub max_p95_regression_bps: u32,
    pub max_p99_regression_bps: u32,
    pub max_rss_regression_bps: u32,
    pub max_binary_regression_bps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wasm_regression_bps: Option<u32>,
    pub max_query_regression_bps: u32,
}

/// Hardware-pinned performance regression receipt (`verify_envelope.perf.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfReceipt {
    #[serde(default = "default_perf_schema")]
    pub schema_version: String,
    pub base_commit_sha: String,
    pub candidate_commit_sha: String,
    pub base_hardware: HardwarePin,
    pub candidate_hardware: HardwarePin,
    pub sample_count: u64,
    pub base_metrics: PerfMetrics,
    pub candidate_metrics: PerfMetrics,
    pub budget: PerfBudget,
}

fn default_perf_schema() -> String {
    VERIFY_ENVELOPE_PERF_SCHEMA.to_string()
}

/// Per-metric exact-integer regression delta in basis points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfMetricDelta {
    pub metric: String,
    pub base: u64,
    pub candidate: u64,
    pub regression_bps: Option<u32>,
    pub budget_bps: u32,
    pub within_budget: bool,
}

/// Deterministic evaluation of a [`PerfReceipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfEvaluation {
    pub schema_version: String,
    pub status: ChaosDrFreshness,
    pub hardware_pin_matched: bool,
    pub deltas: Vec<PerfMetricDelta>,
    pub violations: Vec<VerificationViolation>,
}

fn check_perf_metric(
    metric: &str,
    base: u64,
    candidate: u64,
    budget_bps: u32,
    violations: &mut Vec<VerificationViolation>,
) -> PerfMetricDelta {
    let regression_bps = if candidate <= base {
        Some(0)
    } else if base == 0 {
        None
    } else {
        let diff = (candidate - base) as u128;
        let bps = diff.saturating_mul(BPS_SCALE) / base as u128;
        Some(bps.min(u32::MAX as u128) as u32)
    };
    let within_budget = match regression_bps {
        Some(bps) => bps <= budget_bps,
        None => false,
    };
    if !within_budget {
        violations.push(VerificationViolation {
            code: "PERF_REGRESSION_EXCEEDED".to_string(),
            family: "perf".to_string(),
            message: format!(
                "metric '{}' regressed from {} to {} (delta={:?} bps, budget={} bps)",
                metric, base, candidate, regression_bps, budget_bps
            ),
        });
    }
    PerfMetricDelta {
        metric: metric.to_string(),
        base,
        candidate,
        regression_bps,
        budget_bps,
        within_budget,
    }
}

/// Evaluate a hardware-pinned statistical performance receipt against base commit.
pub fn evaluate_perf(receipt: &PerfReceipt) -> PerfEvaluation {
    let mut violations = Vec::new();
    if receipt.schema_version != VERIFY_ENVELOPE_PERF_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "perf".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                VERIFY_ENVELOPE_PERF_SCHEMA, receipt.schema_version
            ),
        });
    }
    if !model_assets::valid_revision(&receipt.base_commit_sha)
        || !model_assets::valid_revision(&receipt.candidate_commit_sha)
    {
        violations.push(VerificationViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            family: "perf".to_string(),
            message: "base_commit_sha and candidate_commit_sha must be 40-char lowercase hex SHAs"
                .to_string(),
        });
    }

    let hardware_pin_matched = receipt.base_hardware == receipt.candidate_hardware
        && is_valid_sha256_prefixed(&receipt.candidate_hardware.pinned_digest);
    if !hardware_pin_matched {
        violations.push(VerificationViolation {
            code: "HARDWARE_PIN_MISMATCH".to_string(),
            family: "perf".to_string(),
            message: "candidate hardware pin must match base hardware pin with a valid sha256 pinned_digest"
                .to_string(),
        });
    }

    if receipt.sample_count == 0 {
        return PerfEvaluation {
            schema_version: receipt.schema_version.clone(),
            status: if violations.is_empty() {
                ChaosDrFreshness::Unobserved
            } else {
                ChaosDrFreshness::Failing
            },
            hardware_pin_matched,
            deltas: Vec::new(),
            violations,
        };
    }

    let mut deltas = vec![
        check_perf_metric(
            "p50_latency_us",
            receipt.base_metrics.p50_latency_us,
            receipt.candidate_metrics.p50_latency_us,
            receipt.budget.max_p50_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "p95_latency_us",
            receipt.base_metrics.p95_latency_us,
            receipt.candidate_metrics.p95_latency_us,
            receipt.budget.max_p95_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "p99_latency_us",
            receipt.base_metrics.p99_latency_us,
            receipt.candidate_metrics.p99_latency_us,
            receipt.budget.max_p99_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "rss_kib",
            receipt.base_metrics.rss_kib,
            receipt.candidate_metrics.rss_kib,
            receipt.budget.max_rss_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "binary_bytes",
            receipt.base_metrics.binary_bytes,
            receipt.candidate_metrics.binary_bytes,
            receipt.budget.max_binary_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "query_count",
            receipt.base_metrics.query_count,
            receipt.candidate_metrics.query_count,
            receipt.budget.max_query_regression_bps,
            &mut violations,
        ),
    ];

    if let (Some(base_wasm), Some(cand_wasm)) = (
        receipt.base_metrics.wasm_bytes,
        receipt.candidate_metrics.wasm_bytes,
    ) {
        let budget = receipt
            .budget
            .max_wasm_regression_bps
            .unwrap_or(receipt.budget.max_binary_regression_bps);
        deltas.push(check_perf_metric(
            "wasm_bytes",
            base_wasm,
            cand_wasm,
            budget,
            &mut violations,
        ));
    }

    let status = if !violations.is_empty() {
        ChaosDrFreshness::Failing
    } else {
        ChaosDrFreshness::Verified
    };

    PerfEvaluation {
        schema_version: receipt.schema_version.clone(),
        status,
        hardware_pin_matched,
        deltas,
        violations,
    }
}

/// 5-state non-collapsing Chaos / DR freshness receipt (`verify_envelope.chaos_dr.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChaosDrReceipt {
    #[serde(default = "default_chaos_dr_schema")]
    pub schema_version: String,
    pub drill_id: String,
    /// When `true`, explicitly marks this DR/chaos drill out-of-scope (`NotApplicable`).
    #[serde(default)]
    pub not_applicable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_applicable_reason: Option<String>,
    pub current_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tested_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed_at_unix: Option<u64>,
    pub evaluated_at_unix: u64,
    pub max_ttl_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_rpo_seconds: Option<u64>,
    pub target_rpo_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_rto_seconds: Option<u64>,
    pub target_rto_seconds: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_state_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_state_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterexample_ref: Option<String>,
}

fn default_chaos_dr_schema() -> String {
    VERIFY_ENVELOPE_CHAOS_DR_SCHEMA.to_string()
}

/// Deterministic evaluation of a [`ChaosDrReceipt`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChaosDrEvaluation {
    pub schema_version: String,
    pub drill_id: String,
    pub freshness: ChaosDrFreshness,
    pub canonical_dr_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reason: Option<StaleReason>,
    pub violations: Vec<VerificationViolation>,
}

/// Evaluate a Chaos/DR drill receipt into one of the 5 non-collapsing states.
///
/// Unexecuted drills NEVER fabricate green (`Verified`).
pub fn evaluate_chaos_dr(receipt: &ChaosDrReceipt) -> ChaosDrEvaluation {
    let mut violations = Vec::new();
    if receipt.schema_version != VERIFY_ENVELOPE_CHAOS_DR_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "chaos_dr".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                VERIFY_ENVELOPE_CHAOS_DR_SCHEMA, receipt.schema_version
            ),
        });
    }

    if receipt.not_applicable {
        let reason_ok = receipt
            .not_applicable_reason
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty());
        if !reason_ok {
            violations.push(VerificationViolation {
                code: "NOT_APPLICABLE_REASON_REQUIRED".to_string(),
                family: "chaos_dr".to_string(),
                message: "not_applicable chaos/DR drills must supply a non-empty reason"
                    .to_string(),
            });
            return ChaosDrEvaluation {
                schema_version: receipt.schema_version.clone(),
                drill_id: receipt.drill_id.clone(),
                freshness: ChaosDrFreshness::Failing,
                canonical_dr_state: ChaosDrFreshness::Failing
                    .canonical_dr_label(None)
                    .to_string(),
                stale_reason: None,
                violations,
            };
        }
        return ChaosDrEvaluation {
            schema_version: receipt.schema_version.clone(),
            drill_id: receipt.drill_id.clone(),
            freshness: ChaosDrFreshness::NotApplicable,
            canonical_dr_state: ChaosDrFreshness::NotApplicable
                .canonical_dr_label(None)
                .to_string(),
            stale_reason: None,
            violations,
        };
    }

    // Counterexample or failure checks take highest priority.
    if let Some(ce) = &receipt.counterexample_ref
        && !ce.trim().is_empty()
    {
        violations.push(VerificationViolation {
            code: "CHAOS_DR_COUNTEREXAMPLE".to_string(),
            family: "chaos_dr".to_string(),
            message: format!(
                "chaos/DR drill '{}' recorded counterexample '{}'",
                receipt.drill_id, ce
            ),
        });
    }

    // Unobserved check: no execution timestamp or no restored-state digest means unexecuted.
    let (Some(executed_at), Some(restored_digest)) = (
        receipt.executed_at_unix,
        receipt.restored_state_digest.as_deref(),
    ) else {
        let freshness = if !violations.is_empty() {
            ChaosDrFreshness::Failing
        } else {
            ChaosDrFreshness::Unobserved
        };
        return ChaosDrEvaluation {
            schema_version: receipt.schema_version.clone(),
            drill_id: receipt.drill_id.clone(),
            freshness,
            canonical_dr_state: freshness.canonical_dr_label(None).to_string(),
            stale_reason: None,
            violations,
        };
    };

    if !is_valid_sha256_prefixed(restored_digest) {
        violations.push(VerificationViolation {
            code: "INVALID_RESTORED_STATE_DIGEST".to_string(),
            family: "chaos_dr".to_string(),
            message: format!(
                "restored_state_digest '{}' must be sha256:<64-hex>",
                restored_digest
            ),
        });
    }
    if let Some(expected) = receipt.expected_state_digest.as_deref()
        && expected != restored_digest
    {
        violations.push(VerificationViolation {
            code: "RESTORED_STATE_DIGEST_MISMATCH".to_string(),
            family: "chaos_dr".to_string(),
            message: format!(
                "restored_state_digest '{}' does not match expected '{}'",
                restored_digest, expected
            ),
        });
    }
    match receipt.measured_rpo_seconds {
        Some(rpo) if rpo > receipt.target_rpo_seconds => {
            violations.push(VerificationViolation {
                code: "RPO_OBJECTIVE_EXCEEDED".to_string(),
                family: "chaos_dr".to_string(),
                message: format!(
                    "measured RPO {}s exceeds target {}s",
                    rpo, receipt.target_rpo_seconds
                ),
            });
        }
        None => {
            violations.push(VerificationViolation {
                code: "MISSING_MEASURED_RPO".to_string(),
                family: "chaos_dr".to_string(),
                message: "executed DR drill must report measured_rpo_seconds".to_string(),
            });
        }
        _ => {}
    }
    match receipt.measured_rto_seconds {
        Some(rto) if rto > receipt.target_rto_seconds => {
            violations.push(VerificationViolation {
                code: "RTO_OBJECTIVE_EXCEEDED".to_string(),
                family: "chaos_dr".to_string(),
                message: format!(
                    "measured RTO {}s exceeds target {}s",
                    rto, receipt.target_rto_seconds
                ),
            });
        }
        None => {
            violations.push(VerificationViolation {
                code: "MISSING_MEASURED_RTO".to_string(),
                family: "chaos_dr".to_string(),
                message: "executed DR drill must report measured_rto_seconds".to_string(),
            });
        }
        _ => {}
    }

    if !violations.is_empty() {
        return ChaosDrEvaluation {
            schema_version: receipt.schema_version.clone(),
            drill_id: receipt.drill_id.clone(),
            freshness: ChaosDrFreshness::Failing,
            canonical_dr_state: ChaosDrFreshness::Failing
                .canonical_dr_label(None)
                .to_string(),
            stale_reason: None,
            violations,
        };
    }

    // Freshness staleness checks: revision drift and TTL expiry remain distinct.
    if receipt.tested_revision.as_deref() != Some(receipt.current_revision.as_str()) {
        return ChaosDrEvaluation {
            schema_version: receipt.schema_version.clone(),
            drill_id: receipt.drill_id.clone(),
            freshness: ChaosDrFreshness::Stale,
            canonical_dr_state: ChaosDrFreshness::Stale
                .canonical_dr_label(Some(StaleReason::RevisionDrift))
                .to_string(),
            stale_reason: Some(StaleReason::RevisionDrift),
            violations,
        };
    }

    if executed_at > receipt.evaluated_at_unix
        || receipt.evaluated_at_unix.saturating_sub(executed_at) > receipt.max_ttl_seconds
    {
        return ChaosDrEvaluation {
            schema_version: receipt.schema_version.clone(),
            drill_id: receipt.drill_id.clone(),
            freshness: ChaosDrFreshness::Stale,
            canonical_dr_state: ChaosDrFreshness::Stale
                .canonical_dr_label(Some(StaleReason::TtlExpired))
                .to_string(),
            stale_reason: Some(StaleReason::TtlExpired),
            violations,
        };
    }

    ChaosDrEvaluation {
        schema_version: receipt.schema_version.clone(),
        drill_id: receipt.drill_id.clone(),
        freshness: ChaosDrFreshness::Verified,
        canonical_dr_state: ChaosDrFreshness::Verified
            .canonical_dr_label(None)
            .to_string(),
        stale_reason: None,
        violations,
    }
}

/// Composite verification depth envelope (`decapod.verification-envelope.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEnvelopeInput {
    #[serde(default = "default_envelope_schema")]
    pub schema_version: String,
    pub candidate_commit_sha: String,
    #[serde(default)]
    pub flakiness: Vec<FlakinessReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_fuzz: Option<MutationFuzzReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perf: Option<PerfReceipt>,
    #[serde(default)]
    pub chaos_dr: Vec<ChaosDrReceipt>,
}

fn default_envelope_schema() -> String {
    VERIFICATION_ENVELOPE_SCHEMA.to_string()
}

/// Deterministic verdict for a composite verification depth envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEnvelopeVerdict {
    pub schema_version: String,
    pub candidate_commit_sha: String,
    pub overall_status: ChaosDrFreshness,
    pub flakiness_status: ChaosDrFreshness,
    pub mutation_fuzz_status: ChaosDrFreshness,
    pub perf_status: ChaosDrFreshness,
    pub chaos_dr_status: ChaosDrFreshness,
    pub flakiness_results: Vec<FlakinessEvaluation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation_fuzz_result: Option<MutationFuzzEvaluation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perf_result: Option<PerfEvaluation>,
    pub chaos_dr_results: Vec<ChaosDrEvaluation>,
    pub violations: Vec<VerificationViolation>,
    /// Always `false`: standalone envelope checks never substitute for `decapod validate`.
    pub grants_readiness: bool,
    pub evidence_digest: String,
}

/// Evaluate all four verification depth receipt families conservatively.
pub fn evaluate_verification_envelope(
    input: &VerificationEnvelopeInput,
) -> VerificationEnvelopeVerdict {
    let mut violations = Vec::new();
    if input.schema_version != VERIFICATION_ENVELOPE_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "envelope".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                VERIFICATION_ENVELOPE_SCHEMA, input.schema_version
            ),
        });
    }
    if !model_assets::valid_revision(&input.candidate_commit_sha) {
        violations.push(VerificationViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            family: "envelope".to_string(),
            message: format!(
                "candidate_commit_sha '{}' must be a 40-char lowercase hex SHA",
                input.candidate_commit_sha
            ),
        });
    }

    let flakiness_results: Vec<FlakinessEvaluation> =
        input.flakiness.iter().map(evaluate_flakiness).collect();
    let flakiness_status = if flakiness_results.is_empty() {
        ChaosDrFreshness::Unobserved
    } else {
        flakiness_results
            .iter()
            .fold(ChaosDrFreshness::NotApplicable, |acc, item| {
                acc.combine_conservative(item.status)
            })
    };
    for item in &flakiness_results {
        violations.extend(item.violations.clone());
    }

    let mutation_fuzz_result = input.mutation_fuzz.as_ref().map(evaluate_mutation_fuzz);
    let mutation_fuzz_status = mutation_fuzz_result
        .as_ref()
        .map(|r| r.status)
        .unwrap_or(ChaosDrFreshness::Unobserved);
    if let Some(ref mf) = mutation_fuzz_result {
        violations.extend(mf.violations.clone());
    }

    let perf_result = input.perf.as_ref().map(evaluate_perf);
    let perf_status = perf_result
        .as_ref()
        .map(|r| r.status)
        .unwrap_or(ChaosDrFreshness::Unobserved);
    if let Some(ref p) = perf_result {
        violations.extend(p.violations.clone());
    }

    let chaos_dr_results: Vec<ChaosDrEvaluation> =
        input.chaos_dr.iter().map(evaluate_chaos_dr).collect();
    let chaos_dr_status = if chaos_dr_results.is_empty() {
        ChaosDrFreshness::Unobserved
    } else {
        chaos_dr_results
            .iter()
            .fold(ChaosDrFreshness::NotApplicable, |acc, item| {
                acc.combine_conservative(item.freshness)
            })
    };
    for item in &chaos_dr_results {
        violations.extend(item.violations.clone());
    }

    let mut overall_status = flakiness_status
        .combine_conservative(mutation_fuzz_status)
        .combine_conservative(perf_status)
        .combine_conservative(chaos_dr_status);
    if !violations.is_empty() {
        overall_status = overall_status.combine_conservative(ChaosDrFreshness::Failing);
    }

    let evidence_digest = canonical_sha256_prefixed(input);

    VerificationEnvelopeVerdict {
        schema_version: VERIFICATION_ENVELOPE_SCHEMA.to_string(),
        candidate_commit_sha: input.candidate_commit_sha.clone(),
        overall_status,
        flakiness_status,
        mutation_fuzz_status,
        perf_status,
        chaos_dr_status,
        flakiness_results,
        mutation_fuzz_result,
        perf_result,
        chaos_dr_results,
        violations,
        grants_readiness: false,
        evidence_digest,
    }
}

/// Content-addressed AI/ML artifact kinds (`decapod.ai-lineage.v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiArtifactKind {
    PromptTemplate,
    ModelArtifact,
    DatasetSnapshot,
    VectorIndex,
    AgentWorkflow,
    EvalCohort,
}

/// Content-addressed AI/ML lineage node anchored to commit SHA + SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiArtifactNode {
    pub artifact_id: String,
    pub kind: AiArtifactKind,
    pub version_tag: String,
    pub commit_sha: String,
    pub content_digest: String,
    /// For `VectorIndex`: corpus digest recorded when the index was built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_corpus_digest: Option<String>,
    /// For `VectorIndex`: current source corpus digest to compare freshness against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_corpus_digest: Option<String>,
    /// For `VectorIndex`: embedding model digest recorded when the index was built.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_embedding_model_digest: Option<String>,
    /// For `VectorIndex`: current embedding model digest to compare freshness against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_embedding_model_digest: Option<String>,
}

/// Distinguishes deterministic checks from probabilistic / LLM-as-judge evals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvaluatorKind {
    DeterministicCheck,
    LlmAsJudge,
    ProbabilisticMetric,
}

/// Input evaluation gate for an AI/ML lineage manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiEvalGateInput {
    pub gate_id: String,
    pub evaluator_kind: EvaluatorKind,
    pub passed_count: u64,
    pub total_count: u64,
    pub threshold_bps: u32,
    /// Caller claim that this gate is authoritative. Refused for LLM-as-judge
    /// and probabilistic metrics.
    #[serde(default)]
    pub claimed_authoritative: bool,
}

/// Evaluated AI/ML gate with explicit epistemic status and authority boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiEvalGateVerdict {
    pub gate_id: String,
    pub evaluator_kind: EvaluatorKind,
    pub knowledge_status: KnowledgeStatus,
    pub authoritative: bool,
    pub can_grant_verified: bool,
    pub passed_count: u64,
    pub total_count: u64,
    pub pass_rate_bps: Option<u32>,
    pub threshold_met: bool,
}

/// AI/ML artifact lineage manifest (`decapod.ai-lineage.v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiLineageManifest {
    #[serde(default = "default_ai_lineage_schema")]
    pub schema_version: String,
    pub candidate_commit_sha: String,
    /// Hard safety invariant: MUST be `false`. Silent model routing is forbidden.
    pub silent_model_routing: bool,
    /// Hard safety invariant: MUST be `false`. Automatic model/prompt promotion is forbidden.
    pub auto_promotion_enabled: bool,
    #[serde(default)]
    pub artifacts: Vec<AiArtifactNode>,
    #[serde(default)]
    pub eval_gates: Vec<AiEvalGateInput>,
}

fn default_ai_lineage_schema() -> String {
    AI_LINEAGE_SCHEMA.to_string()
}

/// Deterministic evaluation verdict for [`AiLineageManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiLineageVerdict {
    pub schema_version: String,
    pub candidate_commit_sha: String,
    pub status: ChaosDrFreshness,
    pub silent_model_routing: bool,
    pub auto_promotion_enabled: bool,
    pub stale_vector_indexes: Vec<String>,
    pub eval_gate_verdicts: Vec<AiEvalGateVerdict>,
    pub deterministic_gate_count: usize,
    pub probabilistic_gate_count: usize,
    pub can_satisfy_verified_eval_gate: bool,
    /// Always `false`: standalone AI lineage check never substitutes for `decapod validate`.
    pub grants_readiness: bool,
    pub violations: Vec<VerificationViolation>,
    pub lineage_digest: String,
}

fn is_valid_sha256_prefixed(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn is_mutable_floating_tag(tag: &str) -> bool {
    let trimmed = tag.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return true;
    }
    FORBIDDEN_MUTABLE_TAGS
        .iter()
        .any(|forbidden| trimmed == *forbidden || trimmed.ends_with(&format!(":{forbidden}")))
}

fn canonical_sha256_prefixed<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(&bytes))
}

/// Validate content-addressed AI/ML artifact lineage and deterministic vs
/// probabilistic eval gate separation (#2452).
pub fn evaluate_ai_lineage(manifest: &AiLineageManifest) -> AiLineageVerdict {
    let mut violations = Vec::new();
    let mut stale_vector_indexes = Vec::new();

    if manifest.schema_version != AI_LINEAGE_SCHEMA {
        violations.push(VerificationViolation {
            code: "SCHEMA_VERSION_MISMATCH".to_string(),
            family: "ai_lineage".to_string(),
            message: format!(
                "expected schema '{}', got '{}'",
                AI_LINEAGE_SCHEMA, manifest.schema_version
            ),
        });
    }
    if !model_assets::valid_revision(&manifest.candidate_commit_sha) {
        violations.push(VerificationViolation {
            code: "INVALID_COMMIT_ANCHOR".to_string(),
            family: "ai_lineage".to_string(),
            message: format!(
                "candidate_commit_sha '{}' must be a 40-char lowercase hex SHA",
                manifest.candidate_commit_sha
            ),
        });
    }
    if manifest.silent_model_routing {
        violations.push(VerificationViolation {
            code: "SILENT_MODEL_ROUTING_FORBIDDEN".to_string(),
            family: "ai_lineage".to_string(),
            message:
                "silent_model_routing MUST be false; dynamic/silent model routing is forbidden"
                    .to_string(),
        });
    }
    if manifest.auto_promotion_enabled {
        violations.push(VerificationViolation {
            code: "AUTO_PROMOTION_FORBIDDEN".to_string(),
            family: "ai_lineage".to_string(),
            message:
                "auto_promotion_enabled MUST be false; AI/ML artifact promotion requires explicit governed approval"
                    .to_string(),
        });
    }

    for node in &manifest.artifacts {
        if node.artifact_id.trim().is_empty() {
            violations.push(VerificationViolation {
                code: "EMPTY_ARTIFACT_ID".to_string(),
                family: "ai_lineage".to_string(),
                message: "AI lineage artifact_id must not be empty".to_string(),
            });
        }
        if is_mutable_floating_tag(&node.version_tag) {
            violations.push(VerificationViolation {
                code: "MUTABLE_FLOATING_TAG_REFUSED".to_string(),
                family: "ai_lineage".to_string(),
                message: format!(
                    "artifact '{}' uses mutable floating tag '{}'; immutable pinned version required",
                    node.artifact_id, node.version_tag
                ),
            });
        }
        if !model_assets::valid_revision(&node.commit_sha) {
            violations.push(VerificationViolation {
                code: "INVALID_COMMIT_ANCHOR".to_string(),
                family: "ai_lineage".to_string(),
                message: format!(
                    "artifact '{}' commit_sha '{}' must be a 40-char lowercase hex SHA",
                    node.artifact_id, node.commit_sha
                ),
            });
        }
        if !is_valid_sha256_prefixed(&node.content_digest) {
            violations.push(VerificationViolation {
                code: "INVALID_CONTENT_DIGEST".to_string(),
                family: "ai_lineage".to_string(),
                message: format!(
                    "artifact '{}' content_digest '{}' must be sha256:<64-hex>",
                    node.artifact_id, node.content_digest
                ),
            });
        }

        if node.kind == AiArtifactKind::VectorIndex {
            let corpus_fresh = match (
                node.indexed_corpus_digest.as_deref(),
                node.current_corpus_digest.as_deref(),
            ) {
                (Some(indexed), Some(current)) => {
                    is_valid_sha256_prefixed(indexed)
                        && is_valid_sha256_prefixed(current)
                        && indexed == current
                }
                _ => false,
            };
            let embed_fresh = match (
                node.indexed_embedding_model_digest.as_deref(),
                node.current_embedding_model_digest.as_deref(),
            ) {
                (Some(indexed), Some(current)) => {
                    is_valid_sha256_prefixed(indexed)
                        && is_valid_sha256_prefixed(current)
                        && indexed == current
                }
                _ => false,
            };
            if !corpus_fresh || !embed_fresh {
                stale_vector_indexes.push(node.artifact_id.clone());
                violations.push(VerificationViolation {
                    code: "STALE_VECTOR_INDEX".to_string(),
                    family: "ai_lineage".to_string(),
                    message: format!(
                        "vector index '{}' is stale or unanchored (corpus_fresh={}, embedding_model_fresh={})",
                        node.artifact_id, corpus_fresh, embed_fresh
                    ),
                });
            }
        }
    }

    let mut eval_gate_verdicts = Vec::new();
    let mut deterministic_gate_count = 0usize;
    let mut probabilistic_gate_count = 0usize;
    let mut all_deterministic_met = true;

    for gate in &manifest.eval_gates {
        let pass_rate_bps = if gate.total_count == 0 {
            None
        } else {
            let capped = gate.passed_count.min(gate.total_count);
            Some(((capped as u128 * BPS_SCALE) / gate.total_count as u128) as u32)
        };
        let threshold_met = pass_rate_bps.is_some_and(|rate| rate >= gate.threshold_bps);

        match gate.evaluator_kind {
            EvaluatorKind::DeterministicCheck => {
                deterministic_gate_count += 1;
                if gate.total_count == 0 {
                    all_deterministic_met = false;
                    violations.push(VerificationViolation {
                        code: "DETERMINISTIC_EVAL_UNOBSERVED".to_string(),
                        family: "ai_lineage".to_string(),
                        message: format!(
                            "deterministic eval gate '{}' has zero total_count",
                            gate.gate_id
                        ),
                    });
                } else if !threshold_met {
                    all_deterministic_met = false;
                    violations.push(VerificationViolation {
                        code: "DETERMINISTIC_EVAL_FAILED".to_string(),
                        family: "ai_lineage".to_string(),
                        message: format!(
                            "deterministic eval gate '{}' pass rate {:?} bps below threshold {} bps",
                            gate.gate_id, pass_rate_bps, gate.threshold_bps
                        ),
                    });
                }
                eval_gate_verdicts.push(AiEvalGateVerdict {
                    gate_id: gate.gate_id.clone(),
                    evaluator_kind: gate.evaluator_kind,
                    knowledge_status: if gate.total_count == 0 {
                        KnowledgeStatus::UnknownUnavailable
                    } else {
                        KnowledgeStatus::IndependentlyVerified
                    },
                    authoritative: true,
                    can_grant_verified: threshold_met,
                    passed_count: gate.passed_count,
                    total_count: gate.total_count,
                    pass_rate_bps,
                    threshold_met,
                });
            }
            EvaluatorKind::LlmAsJudge | EvaluatorKind::ProbabilisticMetric => {
                probabilistic_gate_count += 1;
                if gate.claimed_authoritative {
                    violations.push(VerificationViolation {
                        code: "PROBABILISTIC_EVAL_CANNOT_GRANT_VERIFIED".to_string(),
                        family: "ai_lineage".to_string(),
                        message: format!(
                            "probabilistic/LLM-as-judge gate '{}' stays strictly InferredHypothesized / non-authoritative and cannot grant VERIFIED readiness",
                            gate.gate_id
                        ),
                    });
                }
                eval_gate_verdicts.push(AiEvalGateVerdict {
                    gate_id: gate.gate_id.clone(),
                    evaluator_kind: gate.evaluator_kind,
                    knowledge_status: KnowledgeStatus::InferredHypothesized,
                    authoritative: false,
                    can_grant_verified: false,
                    passed_count: gate.passed_count,
                    total_count: gate.total_count,
                    pass_rate_bps,
                    threshold_met,
                });
            }
        }
    }

    if deterministic_gate_count == 0 && probabilistic_gate_count > 0 {
        violations.push(VerificationViolation {
            code: "NO_DETERMINISTIC_EVAL_GATE".to_string(),
            family: "ai_lineage".to_string(),
            message:
                "LLM-as-judge or probabilistic evals alone cannot grant VERIFIED readiness without at least one deterministic check"
                    .to_string(),
        });
    }

    let can_satisfy_verified_eval_gate = deterministic_gate_count > 0
        && all_deterministic_met
        && violations.is_empty()
        && !manifest.artifacts.is_empty();

    let status = if !violations.is_empty() {
        if !stale_vector_indexes.is_empty()
            && violations.iter().all(|v| v.code == "STALE_VECTOR_INDEX")
        {
            ChaosDrFreshness::Stale
        } else {
            ChaosDrFreshness::Failing
        }
    } else if (manifest.artifacts.is_empty() && manifest.eval_gates.is_empty())
        || deterministic_gate_count == 0
    {
        ChaosDrFreshness::Unobserved
    } else {
        ChaosDrFreshness::Verified
    };

    let lineage_digest = canonical_sha256_prefixed(manifest);

    AiLineageVerdict {
        schema_version: AI_LINEAGE_SCHEMA.to_string(),
        candidate_commit_sha: manifest.candidate_commit_sha.clone(),
        status,
        silent_model_routing: manifest.silent_model_routing,
        auto_promotion_enabled: manifest.auto_promotion_enabled,
        stale_vector_indexes,
        eval_gate_verdicts,
        deterministic_gate_count,
        probabilistic_gate_count,
        can_satisfy_verified_eval_gate,
        grants_readiness: false,
        violations,
        lineage_digest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SHA: &str = "7b806557b89a26ab274cddb01d6ccef0ca4f9630";
    const BASE_SHA: &str = "eaab6c60f1111111111111111111111111111111";
    const SAMPLE_DIGEST_A: &str =
        "sha256:1111111111111111111111111111111111111111111111111111111111111111";
    const SAMPLE_DIGEST_B: &str =
        "sha256:2222222222222222222222222222222222222222222222222222222222222222";

    #[test]
    fn retry_pass_anti_masking_never_overwrites_as_clean_pass() {
        let receipt = FlakinessReceipt {
            schema_version: VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string(),
            test_id: "tests::network_retry".to_string(),
            commit_sha: SAMPLE_SHA.to_string(),
            total_runs: 10,
            first_attempt_passes: 9,
            retry_passes: 1,
            failures: 0,
            max_flake_rate_bps: 1_500,
            base_total_runs: 10,
            base_flake_or_fail_runs: 1,
            claimed_clean_pass: true,
        };
        let eval = evaluate_flakiness(&receipt);
        assert_eq!(eval.outcome, TestRunOutcome::FlakyPassOnRetry);
        assert!(eval.anti_masking_triggered);
        assert_eq!(eval.status, ChaosDrFreshness::Failing);
        assert!(
            eval.violations
                .iter()
                .any(|v| v.code == "ANTI_MASKING_RETRY_PASS_OVERWRITE")
        );
    }

    #[test]
    fn chaos_dr_unobserved_never_fabricates_verified() {
        let receipt = ChaosDrReceipt {
            schema_version: VERIFY_ENVELOPE_CHAOS_DR_SCHEMA.to_string(),
            drill_id: "dr-failover-us-east".to_string(),
            not_applicable: false,
            not_applicable_reason: None,
            current_revision: SAMPLE_SHA.to_string(),
            tested_revision: None,
            executed_at_unix: None,
            evaluated_at_unix: 1_800_000_000,
            max_ttl_seconds: 86_400,
            measured_rpo_seconds: None,
            target_rpo_seconds: 60,
            measured_rto_seconds: None,
            target_rto_seconds: 300,
            restored_state_digest: None,
            expected_state_digest: Some(SAMPLE_DIGEST_A.to_string()),
            counterexample_ref: None,
        };
        let eval = evaluate_chaos_dr(&receipt);
        assert_eq!(eval.freshness, ChaosDrFreshness::Unobserved);
        assert_eq!(eval.canonical_dr_state, "unexecuted");
    }

    #[test]
    fn ai_lineage_refuses_silent_routing_auto_promotion_and_llm_judge_authority() {
        let manifest = AiLineageManifest {
            schema_version: AI_LINEAGE_SCHEMA.to_string(),
            candidate_commit_sha: SAMPLE_SHA.to_string(),
            silent_model_routing: true,
            auto_promotion_enabled: true,
            artifacts: vec![
                AiArtifactNode {
                    artifact_id: "prompt-main".to_string(),
                    kind: AiArtifactKind::PromptTemplate,
                    version_tag: "latest".to_string(),
                    commit_sha: SAMPLE_SHA.to_string(),
                    content_digest: SAMPLE_DIGEST_A.to_string(),
                    indexed_corpus_digest: None,
                    current_corpus_digest: None,
                    indexed_embedding_model_digest: None,
                    current_embedding_model_digest: None,
                },
                AiArtifactNode {
                    artifact_id: "vec-docs".to_string(),
                    kind: AiArtifactKind::VectorIndex,
                    version_tag: "v1.2.0".to_string(),
                    commit_sha: SAMPLE_SHA.to_string(),
                    content_digest: SAMPLE_DIGEST_A.to_string(),
                    indexed_corpus_digest: Some(SAMPLE_DIGEST_A.to_string()),
                    current_corpus_digest: Some(SAMPLE_DIGEST_B.to_string()),
                    indexed_embedding_model_digest: Some(SAMPLE_DIGEST_A.to_string()),
                    current_embedding_model_digest: Some(SAMPLE_DIGEST_A.to_string()),
                },
            ],
            eval_gates: vec![AiEvalGateInput {
                gate_id: "judge-helpfulness".to_string(),
                evaluator_kind: EvaluatorKind::LlmAsJudge,
                passed_count: 100,
                total_count: 100,
                threshold_bps: 9_000,
                claimed_authoritative: true,
            }],
        };

        let verdict = evaluate_ai_lineage(&manifest);
        assert_eq!(verdict.status, ChaosDrFreshness::Failing);
        assert!(!verdict.can_satisfy_verified_eval_gate);
        assert!(!verdict.grants_readiness);
        assert_eq!(verdict.stale_vector_indexes, vec!["vec-docs"]);
        assert_eq!(
            verdict.eval_gate_verdicts[0].knowledge_status,
            KnowledgeStatus::InferredHypothesized
        );
        assert!(!verdict.eval_gate_verdicts[0].authoritative);
        for code in [
            "SILENT_MODEL_ROUTING_FORBIDDEN",
            "AUTO_PROMOTION_FORBIDDEN",
            "MUTABLE_FLOATING_TAG_REFUSED",
            "STALE_VECTOR_INDEX",
            "PROBABILISTIC_EVAL_CANNOT_GRANT_VERIFIED",
            "NO_DETERMINISTIC_EVAL_GATE",
        ] {
            assert!(
                verdict.violations.iter().any(|v| v.code == code),
                "missing expected violation {code}"
            );
        }
    }

    #[test]
    fn wilson_interval_exact_integer_bounds_are_monotonic() {
        let (lo0, hi0) = wilson_interval_95_bps(0, 100).unwrap();
        let (lo50, hi50) = wilson_interval_95_bps(50, 100).unwrap();
        let (lo100, hi100) = wilson_interval_95_bps(100, 100).unwrap();
        assert_eq!(lo0, 0);
        assert!(hi0 < 500);
        assert!(lo50 > 3_900 && hi50 < 6_100);
        assert!(lo100 > 9_500 && hi100 == 10_000);
        assert_eq!(wilson_interval_95_bps(0, 0), None);
    }

    #[test]
    fn perf_hardware_mismatch_fails_closed() {
        let hw_a = HardwarePin {
            arch: "aarch64".to_string(),
            cpu_model: "apple-m3".to_string(),
            os: "macos".to_string(),
            kernel_version: "24.0".to_string(),
            pinned_digest: SAMPLE_DIGEST_A.to_string(),
        };
        let mut hw_b = hw_a.clone();
        hw_b.cpu_model = "x86-xeon".to_string();
        let receipt = PerfReceipt {
            schema_version: VERIFY_ENVELOPE_PERF_SCHEMA.to_string(),
            base_commit_sha: BASE_SHA.to_string(),
            candidate_commit_sha: SAMPLE_SHA.to_string(),
            base_hardware: hw_a,
            candidate_hardware: hw_b,
            sample_count: 30,
            base_metrics: PerfMetrics {
                p50_latency_us: 1000,
                p95_latency_us: 2000,
                p99_latency_us: 3000,
                rss_kib: 65536,
                binary_bytes: 10_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            candidate_metrics: PerfMetrics {
                p50_latency_us: 1000,
                p95_latency_us: 2000,
                p99_latency_us: 3000,
                rss_kib: 65536,
                binary_bytes: 10_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            budget: PerfBudget {
                max_p50_regression_bps: 500,
                max_p95_regression_bps: 500,
                max_p99_regression_bps: 500,
                max_rss_regression_bps: 500,
                max_binary_regression_bps: 500,
                max_wasm_regression_bps: None,
                max_query_regression_bps: 500,
            },
        };
        let eval = evaluate_perf(&receipt);
        assert!(!eval.hardware_pin_matched);
        assert_eq!(eval.status, ChaosDrFreshness::Failing);
    }
}
