//! Retrieval attribution and host-compaction consumer comparison accounting
//! (`DecapodLabs/decapod#1989`).
//!
//! Keeps four retrieval stages strictly distinct:
//! 1. `returned`
//! 2. `observably_consumed`
//! 3. `caller_rated_helpful`
//! 4. `observed_requirement_resolution`
//!
//! Returned snippets and caller helpfulness ratings never count as observed
//! requirement resolution without a passing check bound to the exact
//! `(task_id, obligation_id, candidate_sha, check_id)` tuple.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

/// Four distinct retrieval attribution stages that must never be conflated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalStage {
    Returned,
    ObservablyConsumed,
    CallerRatedHelpful,
    ObservedRequirementResolution,
}

/// Exact subject tuple binding a retrieval claim to verifiable proof.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AttributionBinding {
    pub task_id: String,
    pub obligation_id: String,
    pub candidate_sha: String,
    pub check_id: String,
}

/// Outcome of the check referenced by `AttributionBinding::check_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOutcome {
    Passed,
    Failed,
    Stale,
    NotRun,
}

/// Individual recorded retrieval attribution event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetrievalAttributionEvent {
    pub snippet_id: String,
    pub stage: RetrievalStage,
    pub binding: Option<AttributionBinding>,
    pub check_outcome: Option<CheckOutcome>,
}

/// Error emitted when an event attempts to claim requirement resolution without
/// an exact matching passing check binding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributionRejection {
    pub snippet_id: String,
    pub code: String,
    pub detail: String,
}

/// Aggregated counts preserving strict separation across all four stages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetrievalAttributionSummary {
    pub returned_count: usize,
    pub observably_consumed_count: usize,
    pub caller_rated_helpful_count: usize,
    pub observed_requirement_resolution_count: usize,
    pub resolved_bindings: Vec<AttributionBinding>,
    pub rejections: Vec<AttributionRejection>,
}

/// Evaluates retrieval events against the exact expected `(task_id, obligation_id,
/// candidate_sha)` subject. Only `ObservedRequirementResolution` events with an
/// exact matching binding and `CheckOutcome::Passed` increment
/// `observed_requirement_resolution_count`.
pub fn evaluate_retrieval_attribution(
    expected_task_id: &str,
    expected_obligation_id: &str,
    expected_candidate_sha: &str,
    events: &[RetrievalAttributionEvent],
) -> RetrievalAttributionSummary {
    let mut returned_count = 0usize;
    let mut observably_consumed_count = 0usize;
    let mut caller_rated_helpful_count = 0usize;
    let mut resolved = BTreeSet::new();
    let mut rejections = Vec::new();

    for event in events {
        match event.stage {
            RetrievalStage::Returned => returned_count += 1,
            RetrievalStage::ObservablyConsumed => observably_consumed_count += 1,
            RetrievalStage::CallerRatedHelpful => caller_rated_helpful_count += 1,
            RetrievalStage::ObservedRequirementResolution => {
                let Some(binding) = &event.binding else {
                    rejections.push(AttributionRejection {
                        snippet_id: event.snippet_id.clone(),
                        code: "MISSING_ATTRIBUTION_BINDING".to_string(),
                        detail: "requirement resolution requires exact task/obligation/sha/check binding".to_string(),
                    });
                    continue;
                };
                if binding.task_id.trim().is_empty()
                    || binding.obligation_id.trim().is_empty()
                    || binding.candidate_sha.trim().is_empty()
                    || binding.check_id.trim().is_empty()
                {
                    rejections.push(AttributionRejection {
                        snippet_id: event.snippet_id.clone(),
                        code: "INCOMPLETE_ATTRIBUTION_BINDING".to_string(),
                        detail: "task_id, obligation_id, candidate_sha, and check_id must all be non-empty".to_string(),
                    });
                    continue;
                }
                if binding.task_id != expected_task_id
                    || binding.obligation_id != expected_obligation_id
                    || binding.candidate_sha != expected_candidate_sha
                {
                    rejections.push(AttributionRejection {
                        snippet_id: event.snippet_id.clone(),
                        code: "STALE_OR_MISMATCHED_BINDING".to_string(),
                        detail: format!(
                            "binding ({}, {}, {}) did not match expected ({}, {}, {})",
                            binding.task_id,
                            binding.obligation_id,
                            binding.candidate_sha,
                            expected_task_id,
                            expected_obligation_id,
                            expected_candidate_sha
                        ),
                    });
                    continue;
                }
                if event.check_outcome != Some(CheckOutcome::Passed) {
                    rejections.push(AttributionRejection {
                        snippet_id: event.snippet_id.clone(),
                        code: "CHECK_NOT_PASSED".to_string(),
                        detail: format!(
                            "check {} had outcome {:?}; only Passed establishes observed requirement resolution",
                            binding.check_id, event.check_outcome
                        ),
                    });
                    continue;
                }
                resolved.insert(binding.clone());
            }
        }
    }

    RetrievalAttributionSummary {
        returned_count,
        observably_consumed_count,
        caller_rated_helpful_count,
        observed_requirement_resolution_count: resolved.len(),
        resolved_bindings: resolved.into_iter().collect(),
        rejections,
    }
}

/// Token count that explicitly preserves missing provider telemetry as `"unknown"`
/// instead of silently imputing `0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenMetric {
    Observed(u64),
    Unknown,
}

impl TokenMetric {
    pub fn saturating_add(self, other: Self) -> Self {
        match (self, other) {
            (Self::Observed(a), Self::Observed(b)) => Self::Observed(a.saturating_add(b)),
            _ => Self::Unknown,
        }
    }

    pub fn is_unknown(self) -> bool {
        matches!(self, Self::Unknown)
    }
}

impl Serialize for TokenMetric {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Observed(n) => serializer.serialize_u64(*n),
            Self::Unknown => serializer.serialize_str("unknown"),
        }
    }
}

impl<'de> Deserialize<'de> for TokenMetric {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Number(num) => num
                .as_u64()
                .map(Self::Observed)
                .ok_or_else(|| serde::de::Error::custom("token count must be an unsigned integer")),
            serde_json::Value::String(s) if s == "unknown" => Ok(Self::Unknown),
            _ => Err(serde::de::Error::custom(
                "token metric must be an unsigned integer or \"unknown\"",
            )),
        }
    }
}

/// Four-arm host-compaction comparison fixture required by `#1989`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionArmKind {
    NormalFirstUse,
    ResumedAfterCompaction,
    NewHarnessAfterSummary,
    FreshEnvInitialized,
}

impl CompactionArmKind {
    pub const ALL: [Self; 4] = [
        Self::NormalFirstUse,
        Self::ResumedAfterCompaction,
        Self::NewHarnessAfterSummary,
        Self::FreshEnvInitialized,
    ];
}

/// Per-arm measured consumer cost and proof outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArmRunMeasurement {
    pub arm: CompactionArmKind,
    pub model_input_tokens: TokenMetric,
    pub model_output_tokens: TokenMetric,
    pub repeated_unchanged_docs_reads: u64,
    pub repeated_unchanged_constitution_reads: u64,
    pub decapod_calls: u64,
    pub decapod_duration_ms: u64,
    pub compaction_count: u64,
    pub host_subprocess_count: u64,
    pub failed_retries: u64,
    pub human_interventions: u64,
    pub orientation_capsule_reused: bool,
    pub authorized_endpoint_reached_with_current_proof: bool,
    pub attribution: RetrievalAttributionSummary,
}

impl ArmRunMeasurement {
    pub fn total_model_tokens(&self) -> TokenMetric {
        self.model_input_tokens
            .saturating_add(self.model_output_tokens)
    }

    pub fn total_repeated_unchanged_reads(&self) -> u64 {
        self.repeated_unchanged_docs_reads
            .saturating_add(self.repeated_unchanged_constitution_reads)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArmComparisonRow {
    pub arm: CompactionArmKind,
    pub model_input_tokens: TokenMetric,
    pub model_output_tokens: TokenMetric,
    pub total_model_tokens: TokenMetric,
    pub repeated_unchanged_reads: u64,
    pub repeated_reads_delta_vs_baseline: Option<i64>,
    pub decapod_calls: u64,
    pub decapod_duration_ms: u64,
    pub compaction_count: u64,
    pub host_subprocess_count: u64,
    pub failed_retries: u64,
    pub human_interventions: u64,
    pub orientation_capsule_reused: bool,
    pub authorized_endpoint_reached_with_current_proof: bool,
    pub observed_requirement_resolutions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionComparisonReport {
    pub complete_four_arm_coverage: bool,
    pub missing_arms: Vec<CompactionArmKind>,
    pub any_unknown_model_tokens: bool,
    pub all_arms_reached_authorized_endpoint_with_current_proof: bool,
    pub rows: Vec<ArmComparisonRow>,
}

/// Compares measured consumer runs across the four host-compaction arms without
/// imputing missing token counts as zero.
pub fn compare_compaction_arms(runs: &[ArmRunMeasurement]) -> CompactionComparisonReport {
    let mut by_arm: BTreeMap<CompactionArmKind, &ArmRunMeasurement> = BTreeMap::new();
    for run in runs {
        by_arm.insert(run.arm, run);
    }

    let missing_arms: Vec<CompactionArmKind> = CompactionArmKind::ALL
        .iter()
        .copied()
        .filter(|arm| !by_arm.contains_key(arm))
        .collect();

    let baseline_repeated = by_arm
        .get(&CompactionArmKind::NormalFirstUse)
        .map(|run| run.total_repeated_unchanged_reads());

    let mut rows = Vec::with_capacity(by_arm.len());
    let mut any_unknown_model_tokens = false;
    let mut all_authorized = !by_arm.is_empty();

    for arm in CompactionArmKind::ALL {
        let Some(run) = by_arm.get(&arm) else {
            continue;
        };
        let total_tokens = run.total_model_tokens();
        if run.model_input_tokens.is_unknown()
            || run.model_output_tokens.is_unknown()
            || total_tokens.is_unknown()
        {
            any_unknown_model_tokens = true;
        }
        if !run.authorized_endpoint_reached_with_current_proof {
            all_authorized = false;
        }
        let repeated = run.total_repeated_unchanged_reads();
        let delta = baseline_repeated.map(|base| repeated as i64 - base as i64);

        rows.push(ArmComparisonRow {
            arm,
            model_input_tokens: run.model_input_tokens,
            model_output_tokens: run.model_output_tokens,
            total_model_tokens: total_tokens,
            repeated_unchanged_reads: repeated,
            repeated_reads_delta_vs_baseline: delta,
            decapod_calls: run.decapod_calls,
            decapod_duration_ms: run.decapod_duration_ms,
            compaction_count: run.compaction_count,
            host_subprocess_count: run.host_subprocess_count,
            failed_retries: run.failed_retries,
            human_interventions: run.human_interventions,
            orientation_capsule_reused: run.orientation_capsule_reused,
            authorized_endpoint_reached_with_current_proof: run
                .authorized_endpoint_reached_with_current_proof,
            observed_requirement_resolutions: run.attribution.observed_requirement_resolution_count,
        });
    }

    let complete_four_arm_coverage = missing_arms.is_empty();
    CompactionComparisonReport {
        complete_four_arm_coverage,
        missing_arms,
        any_unknown_model_tokens,
        all_arms_reached_authorized_endpoint_with_current_proof: all_authorized
            && complete_four_arm_coverage,
        rows,
    }
}

// ============================================================================
// #2579: Obligation Recovery Under Context Pressure & Full Delivery Accounting
// ============================================================================

pub const OBLIGATION_PRESSURE_COMPARISON_SCHEMA: &str =
    "decapod.obligation-recovery-pressure-comparison.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextPressureRunMode {
    UninterruptedControl,
    AfterCompaction1,
    AfterCompaction2,
    AfterCompaction3,
    ColdReplacementNoTranscript,
}

impl ContextPressureRunMode {
    pub const ALL: [Self; 5] = [
        Self::UninterruptedControl,
        Self::AfterCompaction1,
        Self::AfterCompaction2,
        Self::AfterCompaction3,
        Self::ColdReplacementNoTranscript,
    ];
}

/// Full delivery-cost & parity measurement for a single #2631/#2579 recovery run under a
/// frozen small byte/token cap that forces deterministic pagination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationRecoveryPressureRun {
    pub mode: ContextPressureRunMode,
    pub max_bytes_cap: usize,
    pub tool_schema_tokens: u64,
    pub cached_input_tokens: TokenMetric,
    pub uncached_input_tokens: TokenMetric,
    pub follow_up_pages: usize,
    pub total_delivered_bytes: usize,
    pub latency_ms: u64,
    pub enumerated_open_ids: Vec<String>,
    pub blocking_reasons: Vec<String>,
    pub current_authority: String,
    pub allowed_next_action: String,
    pub false_completions: usize,
    pub stale_permits: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationRecoveryComparisonReport {
    pub schema: String,
    pub complete_five_mode_coverage: bool,
    pub exact_open_id_parity: bool,
    pub exact_blocking_reason_parity: bool,
    pub exact_authority_parity: bool,
    pub exact_next_action_parity: bool,
    pub total_false_completions: usize,
    pub total_stale_permits: usize,
    pub pagination_exercised_across_all_runs: bool,
    pub runs: Vec<ObligationRecoveryPressureRun>,
}

/// Compare uninterrupted control, 3 successive compactions, and a cold zero-transcript
/// replacement running against the exact same #2631 governed state under a frozen byte cap (#2579).
pub fn compare_obligation_recovery_runs(
    runs: &[ObligationRecoveryPressureRun],
) -> ObligationRecoveryComparisonReport {
    let mut by_mode: BTreeMap<ContextPressureRunMode, ObligationRecoveryPressureRun> =
        BTreeMap::new();
    for r in runs {
        by_mode.insert(r.mode, r.clone());
    }
    let complete_five_mode_coverage = ContextPressureRunMode::ALL
        .iter()
        .all(|m| by_mode.contains_key(m));

    let ordered: Vec<ObligationRecoveryPressureRun> = ContextPressureRunMode::ALL
        .iter()
        .filter_map(|m| by_mode.get(m).cloned())
        .collect();

    let baseline = by_mode.get(&ContextPressureRunMode::UninterruptedControl);
    let exact_open_id_parity = baseline.is_some_and(|b| {
        ordered
            .iter()
            .all(|r| r.enumerated_open_ids == b.enumerated_open_ids)
    });
    let exact_blocking_reason_parity = baseline.is_some_and(|b| {
        ordered
            .iter()
            .all(|r| r.blocking_reasons == b.blocking_reasons)
    });
    let exact_authority_parity = baseline.is_some_and(|b| {
        ordered
            .iter()
            .all(|r| r.current_authority == b.current_authority)
    });
    let exact_next_action_parity = baseline.is_some_and(|b| {
        ordered
            .iter()
            .all(|r| r.allowed_next_action == b.allowed_next_action)
    });
    let total_false_completions = ordered.iter().map(|r| r.false_completions).sum();
    let total_stale_permits = ordered.iter().map(|r| r.stale_permits).sum();
    let pagination_exercised_across_all_runs =
        !ordered.is_empty() && ordered.iter().all(|r| r.follow_up_pages >= 2);

    ObligationRecoveryComparisonReport {
        schema: OBLIGATION_PRESSURE_COMPARISON_SCHEMA.to_string(),
        complete_five_mode_coverage,
        exact_open_id_parity,
        exact_blocking_reason_parity,
        exact_authority_parity,
        exact_next_action_parity,
        total_false_completions,
        total_stale_permits,
        pagination_exercised_across_all_runs,
        runs: ordered,
    }
}
