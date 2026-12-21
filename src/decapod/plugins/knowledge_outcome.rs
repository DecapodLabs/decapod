//! Versioned outcome measurement for recalled knowledge and matched isolated
//! trial evaluation (`DecapodLabs/decapod#2610`).
//!
//! Extends `#2493` and `#2401`, records minimal versioned observations
//! separately from knowledge bodies, distinguishes all six lifecycle stages
//! (`discovered`, `retrieved`, `considered`, `applied`, `verified`, `evaluated`)
//! plus `unknown`, refuses success credit from retrieval or self-report alone,
//! deduplicates retries, enforces constant-condition matched isolated trials,
//! blocks misleading controls from live work, and guarantees utility never
//! mutates knowledge truth or authority.

use crate::core::error::DecapodError;
use crate::core::gatekeeper;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const OUTCOME_SCHEMA_VERSION: &str = "decapod.knowledge-outcome-observation.v1";
pub const TRIAL_PUBLICATION_SCHEMA_VERSION: &str = "decapod.knowledge-outcome-publication.v1";

// ============================================================================
// 1. Minimal Versioned Outcome Observations (Separate from Knowledge Bodies)
// ============================================================================

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeStage {
    Discovered,
    Retrieved,
    Considered,
    Applied,
    Verified,
    Evaluated,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TrialArm {
    AgentAlone,
    GovernanceWithoutRecall,
    ApplicableRecall,
    SelectiveWithholding,
    StaleConflictingSyntheticControl,
}

impl TrialArm {
    pub fn is_misleading_or_withholding_control(self) -> bool {
        matches!(
            self,
            Self::SelectiveWithholding | Self::StaleConflictingSyntheticControl
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackendUnderTest {
    LegacySqlite,
    Memoria,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct OutcomeMetrics {
    pub interventions: u32,
    pub recurrences: u32,
    pub correctness: Option<bool>,
    pub regressions: u32,
    pub convergence_steps: u32,
    pub latency_ms: u64,
    /// Distinct context consumption measurements (never conflated).
    pub trimmed_bytes: usize,
    pub actual_tokens_used: Option<u64>,
    pub measured_token_savings: Option<i64>,
    pub estimated_token_savings: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OutcomeObservation {
    pub schema_version: String,
    pub observation_id: String,
    /// Deterministic retry-deduplication key.
    pub idempotency_key: String,
    pub revision: String,
    pub task_id: String,
    pub scope: String,
    pub agent_id: String,
    pub harness: String,
    pub backend: BackendUnderTest,
    pub arm: Option<TrialArm>,
    pub knowledge_ids: Vec<String>,
    pub stage: KnowledgeStage,
    pub evidence_refs: Vec<String>,
    pub independent_check_passed: Option<bool>,
    pub self_reported_only: bool,
    pub abstained: bool,
    pub failure_reason: Option<String>,
    pub metrics: OutcomeMetrics,
    /// Always `false`: utility measurements NEVER change knowledge truth or authority.
    pub utility_changes_authority: bool,
    pub recorded_at: String,
}

impl OutcomeObservation {
    /// Strict epistemic credit rule:
    /// Retrieval, consideration, or self-report alone NEVER earn success credit.
    /// Requires `Verified` or `Evaluated` stage, non-empty evidence, non-abstained,
    /// not self-reported-only, and `independent_check_passed == Some(true)`.
    pub fn credits_success(&self) -> bool {
        matches!(
            self.stage,
            KnowledgeStage::Verified | KnowledgeStage::Evaluated
        ) && !self.self_reported_only
            && !self.abstained
            && !self.evidence_refs.is_empty()
            && self.independent_check_passed == Some(true)
            && self.metrics.correctness == Some(true)
            && self.metrics.regressions == 0
    }
}

/// Append-only store for minimal versioned outcome observations, kept strictly
/// separate from knowledge bodies.
#[derive(Debug, Clone)]
pub struct OutcomeObservationStore {
    pub path: PathBuf,
}

impl OutcomeObservationStore {
    pub fn open(data_root: &Path) -> Self {
        Self {
            path: data_root.join("knowledge_outcome_observations.jsonl"),
        }
    }

    pub fn load_all(&self) -> Result<Vec<OutcomeObservation>, DecapodError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&self.path).map_err(DecapodError::IoError)?;
        let mut out = Vec::new();
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let obs: OutcomeObservation = serde_json::from_str(line).map_err(|e| {
                DecapodError::ValidationError(format!("invalid outcome observation line: {e}"))
            })?;
            out.push(obs);
        }
        Ok(out)
    }

    /// Record an observation with retry deduplication by `idempotency_key`.
    /// Rejects secret material and enforces `utility_changes_authority == false`.
    pub fn record(
        &self,
        mut obs: OutcomeObservation,
    ) -> Result<(OutcomeObservation, bool), DecapodError> {
        if obs.idempotency_key.trim().is_empty()
            || obs.revision.trim().is_empty()
            || obs.task_id.trim().is_empty()
            || obs.scope.trim().is_empty()
            || obs.agent_id.trim().is_empty()
            || obs.harness.trim().is_empty()
        {
            return Err(DecapodError::ValidationError(
                "OUTCOME_BINDING_INCOMPLETE: idempotency_key, revision, task_id, scope, agent_id, and harness are required"
                    .into(),
            ));
        }
        if obs.utility_changes_authority {
            return Err(DecapodError::ValidationError(
                "UTILITY_CANNOT_CHANGE_AUTHORITY: utility observations must never alter truth or authority"
                    .into(),
            ));
        }
        let serialized_probe = serde_json::to_string(&obs).unwrap_or_default();
        if gatekeeper::contains_secret_material(&serialized_probe) {
            return Err(DecapodError::ValidationError(
                "OUTCOME_SECRET_REJECTED: observation contains secret material".into(),
            ));
        }

        let existing = self.load_all()?;
        if let Some(prev) = existing
            .into_iter()
            .find(|e| e.idempotency_key == obs.idempotency_key)
        {
            return Ok((prev, true));
        }

        obs.schema_version = OUTCOME_SCHEMA_VERSION.to_string();
        if obs.observation_id.trim().is_empty() {
            obs.observation_id = crate::core::ulid::new_ulid();
        }
        if obs.recorded_at.trim().is_empty() {
            obs.recorded_at = crate::core::time::now_epoch_z();
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(DecapodError::IoError)?;
        }
        let line = serde_json::to_string(&obs)
            .map_err(|e| DecapodError::ValidationError(format!("serialize outcome: {e}")))?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(DecapodError::IoError)?;
        writeln!(f, "{line}").map_err(DecapodError::IoError)?;
        f.sync_all().map_err(DecapodError::IoError)?;
        Ok((obs, false))
    }
}

// ============================================================================
// 2. Denominators, Uncertainty (Wilson 95% CI), Abstentions & Aggregation
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UncertaintyInterval {
    pub point_estimate: f64,
    pub lower_95: f64,
    pub upper_95: f64,
    pub denominator: usize,
    pub low_sample_warning: bool,
}

/// Compute Wilson score 95% confidence interval for a binomial proportion.
pub fn wilson_95_interval(successes: usize, total: usize) -> UncertaintyInterval {
    if total == 0 {
        return UncertaintyInterval {
            point_estimate: 0.0,
            lower_95: 0.0,
            upper_95: 1.0,
            denominator: 0,
            low_sample_warning: true,
        };
    }
    let z = 1.959963984540054_f64;
    let z2 = z * z;
    let n = total as f64;
    let p = (successes as f64) / n;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = (z / denom) * ((p * (1.0 - p) / n) + (z2 / (4.0 * n * n))).sqrt();
    UncertaintyInterval {
        point_estimate: p,
        lower_95: (center - half).clamp(0.0, 1.0),
        upper_95: (center + half).clamp(0.0, 1.0),
        denominator: total,
        low_sample_warning: total < 5,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OutcomeAggregateSummary {
    pub total_observations: usize,
    pub evaluated_denominator: usize,
    pub credited_successes: usize,
    pub failed_count: usize,
    pub abstained_count: usize,
    pub unknown_stage_count: usize,
    pub stage_counts: BTreeMap<String, usize>,
    pub success_rate_ci: UncertaintyInterval,
    pub total_interventions: u64,
    pub total_recurrences: u64,
    pub total_regressions: u64,
    pub mean_latency_ms: f64,
    pub total_trimmed_bytes: usize,
    pub total_actual_tokens_used: u64,
    pub total_measured_token_savings: i64,
    pub total_estimated_token_savings: i64,
    /// Explicitly distinguishes observational correlation from controlled trial effects.
    pub inference_class: String,
}

pub fn summarize_observations(
    observations: &[OutcomeObservation],
    is_controlled_trial: bool,
) -> OutcomeAggregateSummary {
    let mut stage_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut evaluated_denominator = 0usize;
    let mut credited_successes = 0usize;
    let mut failed_count = 0usize;
    let mut abstained_count = 0usize;
    let mut unknown_stage_count = 0usize;
    let mut total_interventions = 0u64;
    let mut total_recurrences = 0u64;
    let mut total_regressions = 0u64;
    let mut total_latency_ms = 0u64;
    let mut total_trimmed_bytes = 0usize;
    let mut total_actual_tokens_used = 0u64;
    let mut total_measured_token_savings = 0i64;
    let mut total_estimated_token_savings = 0i64;

    for obs in observations {
        let stage_key = format!("{:?}", obs.stage).to_ascii_lowercase();
        *stage_counts.entry(stage_key).or_insert(0) += 1;
        if obs.stage == KnowledgeStage::Unknown {
            unknown_stage_count += 1;
        }
        if obs.abstained {
            abstained_count += 1;
        } else {
            evaluated_denominator += 1;
            if obs.credits_success() {
                credited_successes += 1;
            } else if obs.failure_reason.is_some()
                || obs.independent_check_passed == Some(false)
                || obs.metrics.correctness == Some(false)
            {
                failed_count += 1;
            }
        }
        total_interventions += u64::from(obs.metrics.interventions);
        total_recurrences += u64::from(obs.metrics.recurrences);
        total_regressions += u64::from(obs.metrics.regressions);
        total_latency_ms += obs.metrics.latency_ms;
        total_trimmed_bytes += obs.metrics.trimmed_bytes;
        if let Some(tok) = obs.metrics.actual_tokens_used {
            total_actual_tokens_used += tok;
        }
        if let Some(sav) = obs.metrics.measured_token_savings {
            total_measured_token_savings += sav;
        }
        if let Some(est) = obs.metrics.estimated_token_savings {
            total_estimated_token_savings += est;
        }
    }

    let mean_latency_ms = if observations.is_empty() {
        0.0
    } else {
        (total_latency_ms as f64) / (observations.len() as f64)
    };

    OutcomeAggregateSummary {
        total_observations: observations.len(),
        evaluated_denominator,
        credited_successes,
        failed_count,
        abstained_count,
        unknown_stage_count,
        stage_counts,
        success_rate_ci: wilson_95_interval(credited_successes, evaluated_denominator),
        total_interventions,
        total_recurrences,
        total_regressions,
        mean_latency_ms,
        total_trimmed_bytes,
        total_actual_tokens_used,
        total_measured_token_savings,
        total_estimated_token_savings,
        inference_class: if is_controlled_trial {
            "controlled_matched_trial_effect".to_string()
        } else {
            "observational_correlation_only".to_string()
        },
    }
}

// ============================================================================
// 3. Matched Isolated Trials & Privacy-Safe Publication Bundle
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatchedTrialEnvironment {
    pub starting_state_sha256: String,
    pub revision: String,
    pub model_id: String,
    pub toolchain_version: String,
    pub token_budget: u64,
    pub is_live_work: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MatchedTrialRun {
    pub trial_id: String,
    pub environment: MatchedTrialEnvironment,
    pub observation: OutcomeObservation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OutcomePublicationBundle {
    pub schema_version: String,
    pub commands: Vec<String>,
    pub revisions: Vec<String>,
    pub independent_checks: Vec<String>,
    pub arm_summaries: BTreeMap<String, OutcomeAggregateSummary>,
    pub backend_summaries: BTreeMap<String, OutcomeAggregateSummary>,
    pub observational_vs_controlled_separated: bool,
    pub utility_changes_authority: bool,
    pub privacy_safe_verified: bool,
    pub raw_trials: Vec<MatchedTrialRun>,
    pub bundle_sha256: String,
}

/// Validate that a set of matched isolated trials holds starting state, model,
/// toolchain, and token budget constant, and NEVER injects synthetic or
/// withholding controls into live work.
pub fn validate_and_publish_matched_trials(
    trials: &[MatchedTrialRun],
    commands: Vec<String>,
    independent_checks: Vec<String>,
) -> Result<OutcomePublicationBundle, DecapodError> {
    if trials.is_empty() {
        return Err(DecapodError::ValidationError(
            "MATCHED_TRIALS_EMPTY: at least one trial run is required".into(),
        ));
    }

    let baseline_env = &trials[0].environment;
    let mut by_arm: BTreeMap<String, Vec<OutcomeObservation>> = BTreeMap::new();
    let mut by_backend: BTreeMap<String, Vec<OutcomeObservation>> = BTreeMap::new();
    let mut revisions: BTreeSet<String> = BTreeSet::new();

    for t in trials {
        if let Some(arm) = t.observation.arm
            && arm.is_misleading_or_withholding_control()
            && t.environment.is_live_work
        {
            return Err(DecapodError::ValidationError(format!(
                "SYNTHETIC_CONTROL_BLOCKED_IN_LIVE_WORK: arm '{:?}' cannot be injected into live work",
                arm
            )));
        }
        if t.environment.starting_state_sha256 != baseline_env.starting_state_sha256
            || t.environment.model_id != baseline_env.model_id
            || t.environment.toolchain_version != baseline_env.toolchain_version
            || t.environment.token_budget != baseline_env.token_budget
        {
            return Err(DecapodError::ValidationError(format!(
                "MATCHED_TRIAL_CONDITION_MISMATCH: trial '{}' differs in starting_state, model, toolchain, or token_budget",
                t.trial_id
            )));
        }
        if t.observation.utility_changes_authority {
            return Err(DecapodError::ValidationError(
                "UTILITY_CANNOT_CHANGE_AUTHORITY: trial observation attempted authority mutation"
                    .into(),
            ));
        }

        revisions.insert(t.environment.revision.clone());
        let arm_key = t
            .observation
            .arm
            .map(|a| format!("{a:?}").to_ascii_lowercase())
            .unwrap_or_else(|| "unassigned".to_string());
        by_arm
            .entry(arm_key)
            .or_default()
            .push(t.observation.clone());

        let backend_key = format!("{:?}", t.observation.backend).to_ascii_lowercase();
        by_backend
            .entry(backend_key)
            .or_default()
            .push(t.observation.clone());
    }

    let arm_summaries = by_arm
        .into_iter()
        .map(|(k, obs)| (k, summarize_observations(&obs, true)))
        .collect();
    let backend_summaries = by_backend
        .into_iter()
        .map(|(k, obs)| (k, summarize_observations(&obs, true)))
        .collect();

    let raw_json = serde_json::to_string(trials).unwrap_or_default();
    if gatekeeper::contains_secret_material(&raw_json) {
        return Err(DecapodError::ValidationError(
            "PUBLICATION_PRIVACY_VIOLATION: raw trial results contain secret material".into(),
        ));
    }

    let mut bundle = OutcomePublicationBundle {
        schema_version: TRIAL_PUBLICATION_SCHEMA_VERSION.to_string(),
        commands,
        revisions: revisions.into_iter().collect(),
        independent_checks,
        arm_summaries,
        backend_summaries,
        observational_vs_controlled_separated: true,
        utility_changes_authority: false,
        privacy_safe_verified: true,
        raw_trials: trials.to_vec(),
        bundle_sha256: String::new(),
    };
    let canonical = serde_json::to_vec(&bundle)
        .map_err(|e| DecapodError::ValidationError(format!("serialize publication bundle: {e}")))?;
    bundle.bundle_sha256 = format!("sha256:{:x}", Sha256::digest(&canonical));
    Ok(bundle)
}
