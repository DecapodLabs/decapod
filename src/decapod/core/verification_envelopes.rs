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
use std::cmp::Ordering;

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

/// Direction of a threshold bound (inclusive maximum vs inclusive minimum).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoundKind {
    /// Inclusive upper bound (`observed <= limit`).
    Maximum,
    /// Inclusive lower bound (`observed >= limit`).
    Minimum,
}

/// Direction of a measurement relative to its baseline or rate domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementDirection {
    Improvement,
    Unchanged,
    Regression,
    ObservedRate,
    Unavailable,
}

/// Exact comparison relation established prior to presentation rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExactRelation {
    /// Exact measurement is strictly below the threshold (`<`).
    LessThan,
    /// Exact measurement equals the threshold (`==`).
    Equal,
    /// Exact measurement is strictly above the threshold (`>`).
    GreaterThan,
    /// Measurement improved relative to baseline (`candidate < base`).
    ImprovementBelowBaseline,
    /// Measurement equaled baseline (`candidate == base`, including `0 == 0`).
    EqualToBaseline,
    /// Baseline is zero while candidate is positive (unbounded regression).
    ZeroBaselineRegression,
    /// Denominator is zero; no rate can be derived.
    ZeroDenominator,
    /// Required operand is missing (never coerced to a measured zero).
    MissingOperand,
    /// Source counts are internally inconsistent (e.g., successes > attempts).
    InconsistentCounts,
    /// Threshold lies outside the supported basis-point domain (`0..=10_000`).
    OutOfDomainThreshold,
    /// No observations were recorded (`total_runs == 0` / `sample_count == 0`).
    NoObservations,
}

/// Exact-integer rational bound comparison retained alongside display rounding.
///
/// For a ratio `numerator / denominator` compared against `threshold_bps / 10_000`,
/// cross-multiplication in `u128` compares `numerator * 10_000` against
/// `threshold_bps * denominator` without floating-point conversion or `u64`
/// overflow across the full `u64` operand domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExactBoundComparison {
    pub unit: String,
    pub bound_kind: BoundKind,
    pub direction: MeasurementDirection,
    pub relation: ExactRelation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub numerator: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denominator: Option<u64>,
    pub threshold_bps: u32,
    pub scale_bps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_bps: Option<u32>,
    #[serde(default)]
    pub display_bps_truncated: bool,
    #[serde(default)]
    pub display_bps_saturated: bool,
    pub passed: bool,
}

fn bps_in_domain(threshold_bps: u32) -> bool {
    (threshold_bps as u128) <= BPS_SCALE
}

/// Compare exact rate `numerator / denominator` against `threshold_bps / 10_000`
/// using exact `u128` cross-multiplication before presentation rounding.
fn evaluate_exact_rate_bound(
    unit: &str,
    bound_kind: BoundKind,
    numerator: u64,
    denominator: u64,
    threshold_bps: u32,
) -> ExactBoundComparison {
    if !bps_in_domain(threshold_bps) {
        let (display_bps, display_bps_truncated, display_bps_saturated) = if denominator == 0 {
            (None, false, false)
        } else {
            let scaled = (numerator as u128) * BPS_SCALE;
            let quot = scaled / (denominator as u128);
            let rem = scaled % (denominator as u128);
            let saturated = quot > u32::MAX as u128;
            (
                Some(quot.min(u32::MAX as u128) as u32),
                rem != 0 || saturated,
                saturated,
            )
        };
        return ExactBoundComparison {
            unit: unit.to_string(),
            bound_kind,
            direction: if denominator == 0 {
                MeasurementDirection::Unavailable
            } else {
                MeasurementDirection::ObservedRate
            },
            relation: ExactRelation::OutOfDomainThreshold,
            base: None,
            candidate: None,
            numerator: Some(numerator),
            denominator: Some(denominator),
            threshold_bps,
            scale_bps: BPS_SCALE as u32,
            display_bps,
            display_bps_truncated,
            display_bps_saturated,
            passed: false,
        };
    }

    if denominator == 0 {
        return ExactBoundComparison {
            unit: unit.to_string(),
            bound_kind,
            direction: MeasurementDirection::Unavailable,
            relation: ExactRelation::ZeroDenominator,
            base: None,
            candidate: None,
            numerator: Some(numerator),
            denominator: Some(0),
            threshold_bps,
            scale_bps: BPS_SCALE as u32,
            display_bps: None,
            display_bps_truncated: false,
            display_bps_saturated: false,
            passed: false,
        };
    }

    let lhs = (numerator as u128) * BPS_SCALE;
    let rhs = (threshold_bps as u128) * (denominator as u128);
    let quot = lhs / (denominator as u128);
    let rem = lhs % (denominator as u128);
    let saturated = quot > u32::MAX as u128;
    let display_bps = Some(quot.min(u32::MAX as u128) as u32);
    let display_bps_truncated = rem != 0 || saturated;

    let relation = match lhs.cmp(&rhs) {
        Ordering::Less => ExactRelation::LessThan,
        Ordering::Equal => ExactRelation::Equal,
        Ordering::Greater => ExactRelation::GreaterThan,
    };
    let passed = match bound_kind {
        BoundKind::Maximum => lhs <= rhs,
        BoundKind::Minimum => lhs >= rhs,
    };

    ExactBoundComparison {
        unit: unit.to_string(),
        bound_kind,
        direction: MeasurementDirection::ObservedRate,
        relation,
        base: None,
        candidate: None,
        numerator: Some(numerator),
        denominator: Some(denominator),
        threshold_bps,
        scale_bps: BPS_SCALE as u32,
        display_bps,
        display_bps_truncated,
        display_bps_saturated: saturated,
        passed,
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ExactBoundComparison>,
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
    // term1 = floor((z2_scaled * BPS_SCALE) * k * (n - k) / n)
    // Compute k * (n - k) <= (2^63)^2 < 2^126 first, then split quotient and
    // remainder by n so scaling by z2_scaled * BPS_SCALE never overflows u128
    // even at n = u64::MAX.
    let kn_minus_k = k * (n - k);
    let coeff = WILSON_Z2_SCALED * BPS_SCALE;
    let term1 = coeff * (kn_minus_k / n) + (coeff * (kn_minus_k % n)) / n;
    let term2 = (WILSON_Z2_SCALED * WILSON_Z2_SCALED) / 4;
    let radicand = term1 + term2;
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

    let threshold_out_of_domain = !bps_in_domain(receipt.max_flake_rate_bps);
    if threshold_out_of_domain {
        violations.push(VerificationViolation {
            code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "test '{}' max_flake_rate_bps {} exceeds supported basis-point domain 0..={}",
                receipt.test_id, receipt.max_flake_rate_bps, BPS_SCALE
            ),
        });
    }

    let base_counts_inconsistent = receipt.base_flake_or_fail_runs > receipt.base_total_runs;
    if base_counts_inconsistent {
        violations.push(VerificationViolation {
            code: "INCONSISTENT_RUN_COUNTS".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "base_flake_or_fail_runs({}) exceeds base_total_runs({})",
                receipt.base_flake_or_fail_runs, receipt.base_total_runs
            ),
        });
    }

    let accounted_u128 = (receipt.first_attempt_passes as u128)
        + (receipt.retry_passes as u128)
        + (receipt.failures as u128);
    let counts_inconsistent = accounted_u128 != (receipt.total_runs as u128);
    if counts_inconsistent {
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

    if receipt.total_runs == 0 {
        let relation = if counts_inconsistent {
            ExactRelation::InconsistentCounts
        } else if threshold_out_of_domain {
            ExactRelation::OutOfDomainThreshold
        } else {
            ExactRelation::NoObservations
        };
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
            anti_masking_triggered,
            comparison: Some(ExactBoundComparison {
                unit: "runs".to_string(),
                bound_kind: BoundKind::Maximum,
                direction: MeasurementDirection::Unavailable,
                relation,
                base: None,
                candidate: None,
                numerator: None,
                denominator: Some(0),
                threshold_bps: receipt.max_flake_rate_bps,
                scale_bps: BPS_SCALE as u32,
                display_bps: None,
                display_bps_truncated: false,
                display_bps_saturated: false,
                passed: false,
            }),
            violations,
        };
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

    // Never derive a rate or confidence interval from inconsistent run counts.
    if counts_inconsistent {
        return FlakinessEvaluation {
            schema_version: receipt.schema_version.clone(),
            test_id: receipt.test_id.clone(),
            status: ChaosDrFreshness::Failing,
            outcome,
            classification: FlakeClassification::InsufficientSample,
            observed_flake_rate_bps: None,
            wilson_lower_bps: None,
            wilson_upper_bps: None,
            anti_masking_triggered,
            comparison: Some(ExactBoundComparison {
                unit: "runs".to_string(),
                bound_kind: BoundKind::Maximum,
                direction: MeasurementDirection::Unavailable,
                relation: ExactRelation::InconsistentCounts,
                base: None,
                candidate: None,
                numerator: None,
                denominator: Some(receipt.total_runs),
                threshold_bps: receipt.max_flake_rate_bps,
                scale_bps: BPS_SCALE as u32,
                display_bps: None,
                display_bps_truncated: false,
                display_bps_saturated: false,
                passed: false,
            }),
            violations,
        };
    }

    // Guaranteed not to overflow or exceed total_runs because accounted_u128 == total_runs.
    let non_clean_events = receipt.retry_passes + receipt.failures;
    let comparison = evaluate_exact_rate_bound(
        "runs",
        BoundKind::Maximum,
        non_clean_events,
        receipt.total_runs,
        receipt.max_flake_rate_bps,
    );
    let observed_flake_rate_bps = comparison.display_bps;
    let wilson = wilson_interval_95_bps(non_clean_events, receipt.total_runs);
    let (wilson_lower_bps, wilson_upper_bps) = match wilson {
        Some((lo, hi)) => (Some(lo), Some(hi)),
        None => (None, None),
    };

    // Commit-correlation classifier:
    // - If candidate fails deterministically (100% failure, zero passes) -> DeterministicRegression
    // - If candidate Wilson lower bound exceeds base Wilson upper bound -> DeterministicRegression
    // - If non-clean events occur but overlap with base flake band -> EnvironmentalFlake
    // - Otherwise WithinBudget (using exact bound comparison, never truncated display bps).
    let classification = if receipt.failures == receipt.total_runs {
        FlakeClassification::DeterministicRegression
    } else if non_clean_events == 0 {
        FlakeClassification::WithinBudget
    } else if receipt.base_total_runs > 0 && !base_counts_inconsistent {
        let base_wilson =
            wilson_interval_95_bps(receipt.base_flake_or_fail_runs, receipt.base_total_runs);
        match (wilson, base_wilson) {
            (Some((cand_lo, _)), Some((_, base_hi))) if cand_lo > base_hi => {
                FlakeClassification::DeterministicRegression
            }
            _ => FlakeClassification::EnvironmentalFlake,
        }
    } else if !comparison.passed && !threshold_out_of_domain {
        FlakeClassification::EnvironmentalFlake
    } else {
        FlakeClassification::WithinBudget
    };

    if !comparison.passed && !threshold_out_of_domain {
        violations.push(VerificationViolation {
            code: "FLAKINESS_BUDGET_EXCEEDED".to_string(),
            family: "flakiness".to_string(),
            message: format!(
                "test '{}' exact flake/failure rate {}/{} runs (displayed={} bps{}) exceeds budget {} bps",
                receipt.test_id,
                non_clean_events,
                receipt.total_runs,
                observed_flake_rate_bps.unwrap_or(0),
                if comparison.display_bps_truncated {
                    " truncated"
                } else {
                    ""
                },
                receipt.max_flake_rate_bps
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
        observed_flake_rate_bps,
        wilson_lower_bps,
        wilson_upper_bps,
        anti_masking_triggered,
        comparison: Some(comparison),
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
    /// Uncovered mutant remainder (`mutants_generated - (killed + survived + timed_out)`)
    /// when partial accounting is consistent (`total_accounted <= mutants_generated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncovered_mutants: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ExactBoundComparison>,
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

    let threshold_out_of_domain = !bps_in_domain(receipt.min_kill_rate_bps);
    if threshold_out_of_domain {
        violations.push(VerificationViolation {
            code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "min_kill_rate_bps {} exceeds supported basis-point domain 0..={}",
                receipt.min_kill_rate_bps, BPS_SCALE
            ),
        });
    }

    let total_accounted_u128 = (receipt.mutants_killed as u128)
        + (receipt.mutants_survived as u128)
        + (receipt.mutants_timed_out as u128);
    let mutants_inconsistent = total_accounted_u128 > (receipt.mutants_generated as u128);
    if mutants_inconsistent {
        violations.push(VerificationViolation {
            code: "INCONSISTENT_MUTANT_COUNTS".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "killed({}) + survived({}) + timed_out({}) = {} exceeds mutants_generated ({})",
                receipt.mutants_killed,
                receipt.mutants_survived,
                receipt.mutants_timed_out,
                total_accounted_u128,
                receipt.mutants_generated
            ),
        });
    }

    if receipt.fuzz_crashes > receipt.fuzz_executions {
        violations.push(VerificationViolation {
            code: "INCONSISTENT_FUZZ_COUNTS".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!(
                "fuzz_crashes ({}) exceeds fuzz_executions ({})",
                receipt.fuzz_crashes, receipt.fuzz_executions
            ),
        });
    }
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
    if let Some(digest) = &receipt.corpus_digest
        && !is_valid_sha256_prefixed(digest)
    {
        violations.push(VerificationViolation {
            code: "INVALID_CORPUS_DIGEST".to_string(),
            family: "mutation_fuzz".to_string(),
            message: format!("corpus_digest '{}' must be sha256:<64-hex>", digest),
        });
    }

    let uncovered_mutants = if mutants_inconsistent {
        None
    } else {
        Some(receipt.mutants_generated - total_accounted_u128 as u64)
    };

    if receipt.mutants_generated == 0 && receipt.fuzz_executions == 0 {
        let relation = if mutants_inconsistent {
            ExactRelation::InconsistentCounts
        } else if threshold_out_of_domain {
            ExactRelation::OutOfDomainThreshold
        } else {
            ExactRelation::NoObservations
        };
        return MutationFuzzEvaluation {
            schema_version: receipt.schema_version.clone(),
            status: if violations.is_empty() {
                ChaosDrFreshness::Unobserved
            } else {
                ChaosDrFreshness::Failing
            },
            kill_rate_bps: None,
            uncovered_mutants,
            comparison: Some(ExactBoundComparison {
                unit: "mutants".to_string(),
                bound_kind: BoundKind::Minimum,
                direction: MeasurementDirection::Unavailable,
                relation,
                base: None,
                candidate: None,
                numerator: if mutants_inconsistent {
                    None
                } else {
                    Some(receipt.mutants_killed)
                },
                denominator: Some(0),
                threshold_bps: receipt.min_kill_rate_bps,
                scale_bps: BPS_SCALE as u32,
                display_bps: None,
                display_bps_truncated: false,
                display_bps_saturated: false,
                passed: false,
            }),
            violations,
        };
    }

    let (kill_rate_bps, comparison) = if mutants_inconsistent {
        (
            None,
            Some(ExactBoundComparison {
                unit: "mutants".to_string(),
                bound_kind: BoundKind::Minimum,
                direction: MeasurementDirection::Unavailable,
                relation: ExactRelation::InconsistentCounts,
                base: None,
                candidate: None,
                numerator: None,
                denominator: Some(receipt.mutants_generated),
                threshold_bps: receipt.min_kill_rate_bps,
                scale_bps: BPS_SCALE as u32,
                display_bps: None,
                display_bps_truncated: false,
                display_bps_saturated: false,
                passed: false,
            }),
        )
    } else if receipt.mutants_generated > 0 {
        let cmp = evaluate_exact_rate_bound(
            "mutants",
            BoundKind::Minimum,
            receipt.mutants_killed,
            receipt.mutants_generated,
            receipt.min_kill_rate_bps,
        );
        if !cmp.passed && !threshold_out_of_domain {
            violations.push(VerificationViolation {
                code: "MUTATION_KILL_RATE_BELOW_FLOOR".to_string(),
                family: "mutation_fuzz".to_string(),
                message: format!(
                    "mutation kill rate {}/{} mutants (displayed={} bps{}) is below required floor {} bps",
                    receipt.mutants_killed,
                    receipt.mutants_generated,
                    cmp.display_bps.unwrap_or(0),
                    if cmp.display_bps_truncated {
                        " truncated"
                    } else {
                        ""
                    },
                    receipt.min_kill_rate_bps
                ),
            });
        }
        (cmp.display_bps, Some(cmp))
    } else {
        let cmp = evaluate_exact_rate_bound(
            "mutants",
            BoundKind::Minimum,
            receipt.mutants_killed,
            0,
            receipt.min_kill_rate_bps,
        );
        (None, Some(cmp))
    };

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

    let status = if !violations.is_empty() {
        ChaosDrFreshness::Failing
    } else {
        ChaosDrFreshness::Verified
    };

    MutationFuzzEvaluation {
        schema_version: receipt.schema_version.clone(),
        status,
        kill_rate_bps,
        uncovered_mutants,
        comparison,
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
    pub base: Option<u64>,
    pub candidate: Option<u64>,
    pub regression_bps: Option<u32>,
    pub budget_bps: u32,
    pub within_budget: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ExactBoundComparison>,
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
    unit: &str,
    base: u64,
    candidate: u64,
    budget_bps: u32,
    violations: &mut Vec<VerificationViolation>,
) -> PerfMetricDelta {
    let out_of_domain = !bps_in_domain(budget_bps);
    if out_of_domain {
        violations.push(VerificationViolation {
            code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
            family: "perf".to_string(),
            message: format!(
                "metric '{}' budget_bps {} exceeds supported basis-point domain 0..={}",
                metric, budget_bps, BPS_SCALE
            ),
        });
    }

    let (direction, diff_opt, display_bps, display_bps_truncated, display_bps_saturated) =
        if candidate < base {
            (
                MeasurementDirection::Improvement,
                Some(0u64),
                Some(0u32),
                false,
                false,
            )
        } else if candidate == base {
            (
                MeasurementDirection::Unchanged,
                Some(0u64),
                Some(0u32),
                false,
                false,
            )
        } else if base == 0 {
            (
                MeasurementDirection::Regression,
                Some(candidate),
                None,
                false,
                false,
            )
        } else {
            let diff = candidate - base;
            let scaled = (diff as u128) * BPS_SCALE;
            let quot = scaled / (base as u128);
            let rem = scaled % (base as u128);
            let saturated = quot > u32::MAX as u128;
            (
                MeasurementDirection::Regression,
                Some(diff),
                Some(quot.min(u32::MAX as u128) as u32),
                rem != 0 || saturated,
                saturated,
            )
        };

    let (relation, within_budget) = if out_of_domain {
        (ExactRelation::OutOfDomainThreshold, false)
    } else if candidate < base {
        (ExactRelation::ImprovementBelowBaseline, true)
    } else if candidate == base {
        (ExactRelation::EqualToBaseline, true)
    } else if base == 0 {
        (ExactRelation::ZeroBaselineRegression, false)
    } else {
        let diff = candidate - base;
        let lhs = (diff as u128) * BPS_SCALE;
        let rhs = (budget_bps as u128) * (base as u128);
        match lhs.cmp(&rhs) {
            Ordering::Less => (ExactRelation::LessThan, true),
            Ordering::Equal => (ExactRelation::Equal, true),
            Ordering::Greater => (ExactRelation::GreaterThan, false),
        }
    };

    if !within_budget && !out_of_domain {
        violations.push(VerificationViolation {
            code: "PERF_REGRESSION_EXCEEDED".to_string(),
            family: "perf".to_string(),
            message: format!(
                "metric '{}' ({}) regressed from {} to {} (exact delta={:?}/{}, displayed={:?} bps{}, budget={} bps, relation={:?})",
                metric,
                unit,
                base,
                candidate,
                diff_opt,
                base,
                display_bps,
                if display_bps_truncated {
                    " truncated"
                } else {
                    ""
                },
                budget_bps,
                relation
            ),
        });
    }

    let comparison = ExactBoundComparison {
        unit: unit.to_string(),
        bound_kind: BoundKind::Maximum,
        direction,
        relation,
        base: Some(base),
        candidate: Some(candidate),
        numerator: diff_opt,
        denominator: Some(base),
        threshold_bps: budget_bps,
        scale_bps: BPS_SCALE as u32,
        display_bps,
        display_bps_truncated,
        display_bps_saturated,
        passed: within_budget,
    };

    PerfMetricDelta {
        metric: metric.to_string(),
        base: Some(base),
        candidate: Some(candidate),
        regression_bps: display_bps,
        budget_bps,
        within_budget,
        comparison: Some(comparison),
    }
}

fn check_optional_perf_metric(
    metric: &str,
    unit: &str,
    base: Option<u64>,
    candidate: Option<u64>,
    explicit_budget_bps: Option<u32>,
    fallback_budget_bps: u32,
    violations: &mut Vec<VerificationViolation>,
) -> Option<PerfMetricDelta> {
    match (base, candidate) {
        (Some(base_val), Some(cand_val)) => {
            let budget = explicit_budget_bps.unwrap_or(fallback_budget_bps);
            Some(check_perf_metric(
                metric, unit, base_val, cand_val, budget, violations,
            ))
        }
        (None, None) => {
            let budget = explicit_budget_bps?;
            let out_of_domain = !bps_in_domain(budget);
            if out_of_domain {
                violations.push(VerificationViolation {
                    code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
                    family: "perf".to_string(),
                    message: format!(
                        "metric '{}' explicit budget_bps {} exceeds supported basis-point domain 0..={}",
                        metric, budget, BPS_SCALE
                    ),
                });
            }
            violations.push(VerificationViolation {
                code: "MISSING_METRIC_OPERAND".to_string(),
                family: "perf".to_string(),
                message: format!(
                    "metric '{}' declares explicit budget {} bps but both base and candidate operands are absent",
                    metric, budget
                ),
            });
            Some(PerfMetricDelta {
                metric: metric.to_string(),
                base: None,
                candidate: None,
                regression_bps: None,
                budget_bps: budget,
                within_budget: false,
                comparison: Some(ExactBoundComparison {
                    unit: unit.to_string(),
                    bound_kind: BoundKind::Maximum,
                    direction: MeasurementDirection::Unavailable,
                    relation: if out_of_domain {
                        ExactRelation::OutOfDomainThreshold
                    } else {
                        ExactRelation::MissingOperand
                    },
                    base: None,
                    candidate: None,
                    numerator: None,
                    denominator: None,
                    threshold_bps: budget,
                    scale_bps: BPS_SCALE as u32,
                    display_bps: None,
                    display_bps_truncated: false,
                    display_bps_saturated: false,
                    passed: false,
                }),
            })
        }
        (base_opt, cand_opt) => {
            let budget = explicit_budget_bps.unwrap_or(fallback_budget_bps);
            let out_of_domain = !bps_in_domain(budget);
            if out_of_domain {
                violations.push(VerificationViolation {
                    code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
                    family: "perf".to_string(),
                    message: format!(
                        "metric '{}' budget_bps {} exceeds supported basis-point domain 0..={}",
                        metric, budget, BPS_SCALE
                    ),
                });
            }
            let missing_side = if base_opt.is_none() {
                "base"
            } else {
                "candidate"
            };
            violations.push(VerificationViolation {
                code: "MISSING_METRIC_OPERAND".to_string(),
                family: "perf".to_string(),
                message: format!(
                    "metric '{}' is missing its {} operand (base={:?}, candidate={:?}); a missing operand is never a measured zero",
                    metric, missing_side, base_opt, cand_opt
                ),
            });
            Some(PerfMetricDelta {
                metric: metric.to_string(),
                base: base_opt,
                candidate: cand_opt,
                regression_bps: None,
                budget_bps: budget,
                within_budget: false,
                comparison: Some(ExactBoundComparison {
                    unit: unit.to_string(),
                    bound_kind: BoundKind::Maximum,
                    direction: MeasurementDirection::Unavailable,
                    relation: ExactRelation::MissingOperand,
                    base: base_opt,
                    candidate: cand_opt,
                    numerator: None,
                    denominator: base_opt,
                    threshold_bps: budget,
                    scale_bps: BPS_SCALE as u32,
                    display_bps: None,
                    display_bps_truncated: false,
                    display_bps_saturated: false,
                    passed: false,
                }),
            })
        }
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
        for (metric, budget) in [
            ("p50_latency_us", receipt.budget.max_p50_regression_bps),
            ("p95_latency_us", receipt.budget.max_p95_regression_bps),
            ("p99_latency_us", receipt.budget.max_p99_regression_bps),
            ("rss_kib", receipt.budget.max_rss_regression_bps),
            ("binary_bytes", receipt.budget.max_binary_regression_bps),
            ("query_count", receipt.budget.max_query_regression_bps),
        ] {
            if !bps_in_domain(budget) {
                violations.push(VerificationViolation {
                    code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
                    family: "perf".to_string(),
                    message: format!(
                        "metric '{}' budget_bps {} exceeds supported basis-point domain 0..={}",
                        metric, budget, BPS_SCALE
                    ),
                });
            }
        }
        if let Some(wasm_budget) = receipt.budget.max_wasm_regression_bps
            && !bps_in_domain(wasm_budget)
        {
            violations.push(VerificationViolation {
                code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
                family: "perf".to_string(),
                message: format!(
                    "metric 'wasm_bytes' budget_bps {} exceeds supported basis-point domain 0..={}",
                    wasm_budget, BPS_SCALE
                ),
            });
        }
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
            "us",
            receipt.base_metrics.p50_latency_us,
            receipt.candidate_metrics.p50_latency_us,
            receipt.budget.max_p50_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "p95_latency_us",
            "us",
            receipt.base_metrics.p95_latency_us,
            receipt.candidate_metrics.p95_latency_us,
            receipt.budget.max_p95_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "p99_latency_us",
            "us",
            receipt.base_metrics.p99_latency_us,
            receipt.candidate_metrics.p99_latency_us,
            receipt.budget.max_p99_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "rss_kib",
            "kib",
            receipt.base_metrics.rss_kib,
            receipt.candidate_metrics.rss_kib,
            receipt.budget.max_rss_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "binary_bytes",
            "bytes",
            receipt.base_metrics.binary_bytes,
            receipt.candidate_metrics.binary_bytes,
            receipt.budget.max_binary_regression_bps,
            &mut violations,
        ),
        check_perf_metric(
            "query_count",
            "queries",
            receipt.base_metrics.query_count,
            receipt.candidate_metrics.query_count,
            receipt.budget.max_query_regression_bps,
            &mut violations,
        ),
    ];

    if let Some(wasm_delta) = check_optional_perf_metric(
        "wasm_bytes",
        "bytes",
        receipt.base_metrics.wasm_bytes,
        receipt.candidate_metrics.wasm_bytes,
        receipt.budget.max_wasm_regression_bps,
        receipt.budget.max_binary_regression_bps,
        &mut violations,
    ) {
        deltas.push(wasm_delta);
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<ExactBoundComparison>,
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
        let counts_inconsistent = gate.passed_count > gate.total_count;
        let threshold_out_of_domain = !bps_in_domain(gate.threshold_bps);

        if counts_inconsistent {
            violations.push(VerificationViolation {
                code: "INCONSISTENT_EVAL_COUNTS".to_string(),
                family: "ai_lineage".to_string(),
                message: format!(
                    "eval gate '{}' passed_count ({}) exceeds total_count ({})",
                    gate.gate_id, gate.passed_count, gate.total_count
                ),
            });
        }
        if threshold_out_of_domain {
            violations.push(VerificationViolation {
                code: "THRESHOLD_OUT_OF_DOMAIN".to_string(),
                family: "ai_lineage".to_string(),
                message: format!(
                    "eval gate '{}' threshold_bps {} exceeds supported basis-point domain 0..={}",
                    gate.gate_id, gate.threshold_bps, BPS_SCALE
                ),
            });
        }

        let comparison = if counts_inconsistent {
            ExactBoundComparison {
                unit: "cases".to_string(),
                bound_kind: BoundKind::Minimum,
                direction: MeasurementDirection::Unavailable,
                relation: ExactRelation::InconsistentCounts,
                base: None,
                candidate: None,
                numerator: None,
                denominator: Some(gate.total_count),
                threshold_bps: gate.threshold_bps,
                scale_bps: BPS_SCALE as u32,
                display_bps: None,
                display_bps_truncated: false,
                display_bps_saturated: false,
                passed: false,
            }
        } else {
            evaluate_exact_rate_bound(
                "cases",
                BoundKind::Minimum,
                gate.passed_count,
                gate.total_count,
                gate.threshold_bps,
            )
        };
        let pass_rate_bps = comparison.display_bps;
        let threshold_met = comparison.passed;

        match gate.evaluator_kind {
            EvaluatorKind::DeterministicCheck => {
                deterministic_gate_count += 1;
                if counts_inconsistent || threshold_out_of_domain {
                    all_deterministic_met = false;
                } else if gate.total_count == 0 {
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
                            "deterministic eval gate '{}' exact pass rate {}/{} cases (displayed={:?} bps{}) below threshold {} bps",
                            gate.gate_id,
                            gate.passed_count,
                            gate.total_count,
                            pass_rate_bps,
                            if comparison.display_bps_truncated {
                                " truncated"
                            } else {
                                ""
                            },
                            gate.threshold_bps
                        ),
                    });
                }
                eval_gate_verdicts.push(AiEvalGateVerdict {
                    gate_id: gate.gate_id.clone(),
                    evaluator_kind: gate.evaluator_kind,
                    knowledge_status: if counts_inconsistent
                        || threshold_out_of_domain
                        || gate.total_count == 0
                    {
                        KnowledgeStatus::UnknownUnavailable
                    } else {
                        KnowledgeStatus::IndependentlyVerified
                    },
                    authoritative: true,
                    can_grant_verified: threshold_met
                        && !counts_inconsistent
                        && !threshold_out_of_domain,
                    passed_count: gate.passed_count,
                    total_count: gate.total_count,
                    pass_rate_bps,
                    threshold_met,
                    comparison: Some(comparison),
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
                    comparison: Some(comparison),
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

    #[test]
    fn wilson_interval_exact_integer_bounds_remain_overflow_free_at_u64_max() {
        let (lo_half, hi_half) = wilson_interval_95_bps(u64::MAX / 2, u64::MAX).unwrap();
        assert!(
            (4_999..=5_000).contains(&lo_half) && (5_000..=5_001).contains(&hi_half),
            "expected tight 50% interval at u64::MAX, got ({lo_half}, {hi_half})"
        );
        let (lo_zero, hi_zero) = wilson_interval_95_bps(0, u64::MAX).unwrap();
        assert_eq!((lo_zero, hi_zero), (0, 0));
        let (lo_one, hi_one) = wilson_interval_95_bps(u64::MAX, u64::MAX).unwrap();
        // Exact lower bound n / (n + z^2) is strictly < 1 for every finite n, so floor bps is 9_999.
        assert_eq!((lo_one, hi_one), (9_999, 10_000));
        assert_eq!(wilson_interval_95_bps(11, 10), None);
    }

    #[test]
    fn exact_perf_limits_reject_fractional_overflow_and_sub_bp_on_zero_budget_2955() {
        let base_hw = HardwarePin {
            arch: "aarch64".to_string(),
            cpu_model: "apple-m3".to_string(),
            os: "macos".to_string(),
            kernel_version: "24.0".to_string(),
            pinned_digest: SAMPLE_DIGEST_A.to_string(),
        };
        let make_receipt = |cand_p50: u64, budget_p50: u32| PerfReceipt {
            schema_version: VERIFY_ENVELOPE_PERF_SCHEMA.to_string(),
            base_commit_sha: BASE_SHA.to_string(),
            candidate_commit_sha: SAMPLE_SHA.to_string(),
            base_hardware: base_hw.clone(),
            candidate_hardware: base_hw.clone(),
            sample_count: 40,
            base_metrics: PerfMetrics {
                p50_latency_us: 20_000,
                p95_latency_us: 20_000,
                p99_latency_us: 20_000,
                rss_kib: 100_000,
                binary_bytes: 20_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            candidate_metrics: PerfMetrics {
                p50_latency_us: cand_p50,
                p95_latency_us: 20_000,
                p99_latency_us: 20_000,
                rss_kib: 100_000,
                binary_bytes: 20_000_000,
                wasm_bytes: None,
                query_count: 10,
            },
            budget: PerfBudget {
                max_p50_regression_bps: budget_p50,
                max_p95_regression_bps: 100,
                max_p99_regression_bps: 100,
                max_rss_regression_bps: 100,
                max_binary_regression_bps: 100,
                max_wasm_regression_bps: None,
                max_query_regression_bps: 0,
            },
        };

        // 20,199 vs 20,000 (99.5 bp <= 100 bp) passes.
        let e199 = evaluate_perf(&make_receipt(20_199, 100));
        assert_eq!(e199.status, ChaosDrFreshness::Verified);
        let d199 = &e199.deltas[0];
        assert!(d199.within_budget);
        assert_eq!(d199.regression_bps, Some(99));
        let c199 = d199.comparison.as_ref().unwrap();
        assert_eq!(c199.unit, "us");
        assert_eq!(c199.bound_kind, BoundKind::Maximum);
        assert_eq!(c199.direction, MeasurementDirection::Regression);
        assert_eq!(c199.relation, ExactRelation::LessThan);
        assert_eq!(c199.base, Some(20_000));
        assert_eq!(c199.candidate, Some(20_199));
        assert_eq!(c199.numerator, Some(199));
        assert_eq!(c199.denominator, Some(20_000));
        assert!(c199.display_bps_truncated);

        // 20,200 vs 20,000 (100.0 bp == 100 bp) passes.
        let e200 = evaluate_perf(&make_receipt(20_200, 100));
        assert_eq!(e200.status, ChaosDrFreshness::Verified);
        let c200 = e200.deltas[0].comparison.as_ref().unwrap();
        assert_eq!(c200.relation, ExactRelation::Equal);
        assert_eq!(c200.display_bps, Some(100));
        assert!(!c200.display_bps_truncated);

        // 20,201 vs 20,000 (100.5 bp > 100 bp) MUST fail even though display floor is 100.
        let e201 = evaluate_perf(&make_receipt(20_201, 100));
        assert_eq!(e201.status, ChaosDrFreshness::Failing);
        assert!(!e201.deltas[0].within_budget);
        assert_eq!(e201.deltas[0].regression_bps, Some(100));
        let c201 = e201.deltas[0].comparison.as_ref().unwrap();
        assert_eq!(c201.relation, ExactRelation::GreaterThan);
        assert!(c201.display_bps_truncated);
        assert!(!c201.passed);
        assert!(
            e201.violations
                .iter()
                .any(|v| v.code == "PERF_REGRESSION_EXCEEDED")
        );

        // 20,001 vs 20,000 (0.5 bp > 0 bp) MUST fail with zero budget even though display floor is 0.
        let e_zero = evaluate_perf(&make_receipt(20_001, 0));
        assert_eq!(e_zero.status, ChaosDrFreshness::Failing);
        assert!(!e_zero.deltas[0].within_budget);
        assert_eq!(e_zero.deltas[0].regression_bps, Some(0));
        let c_zero = e_zero.deltas[0].comparison.as_ref().unwrap();
        assert_eq!(c_zero.relation, ExactRelation::GreaterThan);
        assert!(c_zero.display_bps_truncated);
        assert!(!c_zero.passed);
    }

    #[test]
    fn exact_flakiness_limits_and_inconsistent_run_totals_2955() {
        let base_receipt = FlakinessReceipt {
            schema_version: VERIFY_ENVELOPE_FLAKINESS_SCHEMA.to_string(),
            test_id: "core::exact_budget".to_string(),
            commit_sha: SAMPLE_SHA.to_string(),
            total_runs: 20_000,
            first_attempt_passes: 19_800,
            retry_passes: 200,
            failures: 0,
            max_flake_rate_bps: 100,
            base_total_runs: 0,
            base_flake_or_fail_runs: 0,
            claimed_clean_pass: false,
        };

        // 199/20,000 = 99.5 bp <= 100 bp -> Verified.
        let r199 = evaluate_flakiness(&FlakinessReceipt {
            first_attempt_passes: 19_801,
            retry_passes: 199,
            ..base_receipt.clone()
        });
        assert_eq!(r199.status, ChaosDrFreshness::Verified);
        assert_eq!(r199.outcome, TestRunOutcome::FlakyPassOnRetry);
        assert_eq!(
            r199.comparison.as_ref().unwrap().relation,
            ExactRelation::LessThan
        );

        // 200/20,000 = 100.0 bp == 100 bp -> Verified.
        let r200 = evaluate_flakiness(&base_receipt);
        assert_eq!(r200.status, ChaosDrFreshness::Verified);
        assert_eq!(
            r200.comparison.as_ref().unwrap().relation,
            ExactRelation::Equal
        );

        // 201/20,000 = 100.5 bp > 100 bp -> Failing even though display floor is 100.
        let r201 = evaluate_flakiness(&FlakinessReceipt {
            first_attempt_passes: 19_799,
            retry_passes: 201,
            ..base_receipt.clone()
        });
        assert_eq!(r201.status, ChaosDrFreshness::Failing);
        assert_eq!(r201.observed_flake_rate_bps, Some(100));
        assert_eq!(r201.classification, FlakeClassification::EnvironmentalFlake);
        assert_eq!(
            r201.comparison.as_ref().unwrap().relation,
            ExactRelation::GreaterThan
        );
        assert!(
            r201.violations
                .iter()
                .any(|v| v.code == "FLAKINESS_BUDGET_EXCEEDED")
        );

        // 1/20,000 = 0.5 bp > 0 bp -> Failing on zero budget.
        let r_sub = evaluate_flakiness(&FlakinessReceipt {
            first_attempt_passes: 19_999,
            retry_passes: 1,
            max_flake_rate_bps: 0,
            ..base_receipt.clone()
        });
        assert_eq!(r_sub.status, ChaosDrFreshness::Failing);
        assert_eq!(r_sub.observed_flake_rate_bps, Some(0));
        assert!(r_sub.comparison.as_ref().unwrap().display_bps_truncated);
        assert!(
            r_sub
                .violations
                .iter()
                .any(|v| v.code == "FLAKINESS_BUDGET_EXCEEDED")
        );

        // Impossible run counts (zero total with nonzero passes, or u64 sum overflow) reject rate derivation.
        let r_zero_bad = evaluate_flakiness(&FlakinessReceipt {
            total_runs: 0,
            first_attempt_passes: 1,
            retry_passes: 0,
            failures: 0,
            ..base_receipt.clone()
        });
        assert_eq!(r_zero_bad.status, ChaosDrFreshness::Failing);
        assert_eq!(r_zero_bad.observed_flake_rate_bps, None);
        assert!(
            r_zero_bad
                .violations
                .iter()
                .any(|v| v.code == "INCONSISTENT_RUN_COUNTS")
        );

        let r_overflow = evaluate_flakiness(&FlakinessReceipt {
            total_runs: u64::MAX,
            first_attempt_passes: u64::MAX,
            retry_passes: 1,
            failures: 0,
            ..base_receipt
        });
        assert_eq!(r_overflow.status, ChaosDrFreshness::Failing);
        assert_eq!(r_overflow.observed_flake_rate_bps, None);
        assert_eq!(r_overflow.wilson_lower_bps, None);
        assert_eq!(
            r_overflow.comparison.as_ref().unwrap().relation,
            ExactRelation::InconsistentCounts
        );
        assert!(
            r_overflow
                .violations
                .iter()
                .any(|v| v.code == "INCONSISTENT_RUN_COUNTS")
        );
    }

    #[test]
    fn mutation_partial_accounting_and_inconsistent_counts_2955() {
        // Partial accounting permitted: 85 + 5 + 2 = 92 <= 100 -> 8 uncovered mutants reported.
        let partial = evaluate_mutation_fuzz(&MutationFuzzReceipt {
            schema_version: VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA.to_string(),
            commit_sha: SAMPLE_SHA.to_string(),
            mutants_generated: 100,
            mutants_killed: 85,
            mutants_survived: 5,
            mutants_timed_out: 2,
            min_kill_rate_bps: 8_500,
            fuzz_executions: 100_000,
            fuzz_corpus_size: 200,
            fuzz_crashes: 0,
            min_fuzz_executions: 100_000,
            corpus_digest: Some(SAMPLE_DIGEST_A.to_string()),
        });
        assert_eq!(partial.status, ChaosDrFreshness::Verified);
        assert_eq!(partial.kill_rate_bps, Some(8_500));
        assert_eq!(partial.uncovered_mutants, Some(8));
        assert_eq!(
            partial.comparison.as_ref().unwrap().bound_kind,
            BoundKind::Minimum
        );

        // Zero generated with nonzero killed cannot silently pass even when fuzz passes.
        let impossible_zero = evaluate_mutation_fuzz(&MutationFuzzReceipt {
            schema_version: VERIFY_ENVELOPE_MUTATION_FUZZ_SCHEMA.to_string(),
            commit_sha: SAMPLE_SHA.to_string(),
            mutants_generated: 0,
            mutants_killed: 5,
            mutants_survived: 0,
            mutants_timed_out: 0,
            min_kill_rate_bps: 8_500,
            fuzz_executions: 100_000,
            fuzz_corpus_size: 200,
            fuzz_crashes: 0,
            min_fuzz_executions: 100_000,
            corpus_digest: None,
        });
        assert_eq!(impossible_zero.status, ChaosDrFreshness::Failing);
        assert_eq!(impossible_zero.kill_rate_bps, None);
        assert_eq!(impossible_zero.uncovered_mutants, None);
        assert!(
            impossible_zero
                .violations
                .iter()
                .any(|v| v.code == "INCONSISTENT_MUTANT_COUNTS")
        );
    }
}
