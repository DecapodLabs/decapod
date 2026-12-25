use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::error;
use crate::core::store::Store;
use crate::core::time;

#[derive(Args, Debug)]
pub struct EvalCli {
    #[clap(subcommand)]
    pub command: EvalCommand,
}

#[derive(Subcommand, Debug)]
pub enum EvalCommand {
    /// Create a reproducible evaluation plan artifact
    Plan {
        #[clap(long)]
        task_set_id: String,
        #[clap(long = "task-ref")]
        task_refs: Vec<String>,
        #[clap(long, default_value_t = 5)]
        runs_per_variant: u32,
        #[clap(long)]
        model_id: String,
        #[clap(long, default_value = "unknown")]
        agent_version: String,
        #[clap(long, default_value = "unknown")]
        agent_id: String,
        #[clap(long)]
        prompt_hash: String,
        #[clap(long, default_value_t = 42)]
        seed: u64,
        #[clap(long = "tool-version")]
        tool_versions: Vec<String>,
        #[clap(long = "env")]
        env_fingerprint: Vec<String>,
        #[clap(long)]
        judge_model_id: String,
        #[clap(long)]
        judge_prompt_hash: String,
        #[clap(long, default_value_t = 3000)]
        judge_timeout_ms: u64,
        /// Opt-in protected required cases (JSON object or k=v CSV: case_id=...,fixture_version=...,criterion_version=...,input_digest=...,planned_slots=1,independent_criterion=true,partition=regression|adversarial|holdout,holdout_frozen_digest=...,policy_hash=...,compiler_hash=...,test_suite_hash=...,require_failing_baseline=true|false)
        #[clap(long = "required-case")]
        required_cases: Vec<String>,
        /// Optional JSON file declaring an array of protected required case specifications
        #[clap(long)]
        required_cases_file: Option<PathBuf>,
        /// Optional explicit policy or oracle version frozen into plan_hash
        #[clap(long)]
        policy_version: Option<String>,
        /// Optional explicit execution mode contract (distinguishes deterministic offline replay from live reruns)
        #[clap(long, value_enum)]
        execution_mode: Option<EvalExecutionMode>,
        /// Optional canonical repository identity bound to this evaluation plan
        #[clap(long)]
        subject_repo: Option<String>,
        /// Optional exact baseline Git revision bound to this evaluation plan
        #[clap(long)]
        baseline_revision: Option<String>,
        /// Optional exact candidate Git revision bound to this evaluation plan
        #[clap(long)]
        candidate_revision: Option<String>,
        /// Optional exact baseline subject digest bound to this evaluation plan
        #[clap(long)]
        baseline_subject_digest: Option<String>,
        /// Optional exact candidate subject digest bound to this evaluation plan
        #[clap(long)]
        candidate_subject_digest: Option<String>,
        /// Optional exact applicable policy hash frozen into plan_hash
        #[clap(long)]
        policy_hash: Option<String>,
        /// Optional exact applicable compiler/toolchain hash frozen into plan_hash
        #[clap(long)]
        compiler_hash: Option<String>,
        /// Optional exact applicable test-suite hash frozen into plan_hash
        #[clap(long)]
        test_suite_hash: Option<String>,
        /// Optional documented replay or source/fidelity limits preserved on plan and aggregate
        #[clap(long = "replay-fidelity-limit")]
        replay_fidelity_limits: Vec<String>,
    },

    /// Ingest one run result under a plan
    IngestRun {
        #[clap(long)]
        plan_id: String,
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        variant: String,
        #[clap(long)]
        task_ref: String,
        #[clap(long, default_value_t = 1)]
        attempt_index: u32,
        #[clap(long)]
        status: String,
        #[clap(long)]
        failure_reason: Option<String>,
        #[clap(long, default_value_t = 0)]
        duration_ms: u64,
        #[clap(long)]
        cost_usd: Option<f64>,
        #[clap(long)]
        trace_file: Option<PathBuf>,
        #[clap(long)]
        trace_id: Option<String>,
        /// Planned repetition slot index (defaults to attempt_index; retries preserve the original slot)
        #[clap(long)]
        slot_index: Option<u32>,
        /// Prior run_id superseded by this retry attempt (preserves historical run without inflating planned slots)
        #[clap(long)]
        supersedes_run_id: Option<String>,
        /// Independent deterministic criterion outcome (false cannot be overridden by a passing judge verdict)
        #[clap(long)]
        deterministic_criterion_passed: Option<bool>,
        /// Fixture version observed for this run (checked against frozen required_case when present)
        #[clap(long)]
        fixture_version: Option<String>,
        /// Criterion/oracle version observed for this run (checked against frozen required_case when present)
        #[clap(long)]
        criterion_version: Option<String>,
        /// Input identity digest observed for this run (checked against frozen required_case when present)
        #[clap(long)]
        input_digest: Option<String>,
        /// Explicit execution mode observed for this run
        #[clap(long, value_enum)]
        execution_mode: Option<EvalExecutionMode>,
        /// Explicit external-state mode observed for this run (mocked_deterministic required for offline replay)
        #[clap(long, value_enum)]
        external_state_mode: Option<ExternalStateMode>,
        /// Canonical repository identity observed for this run
        #[clap(long)]
        subject_repo: Option<String>,
        /// Exact Git revision observed for this run
        #[clap(long)]
        subject_revision: Option<String>,
        /// Exact subject digest observed for this run
        #[clap(long)]
        subject_digest: Option<String>,
        /// Exact applicable policy hash observed for this run
        #[clap(long)]
        policy_hash: Option<String>,
        /// Exact applicable compiler/toolchain hash observed for this run
        #[clap(long)]
        compiler_hash: Option<String>,
        /// Exact applicable test-suite hash observed for this run
        #[clap(long)]
        test_suite_hash: Option<String>,
        /// Frozen holdout digest observed for this run (verified against frozen holdout case)
        #[clap(long)]
        holdout_frozen_digest: Option<String>,
    },

    /// Validate strict judge JSON contract and persist verdict artifact
    Judge {
        #[clap(long)]
        plan_id: String,
        #[clap(long)]
        run_id: String,
        #[clap(long)]
        json_file: Option<PathBuf>,
        #[clap(long)]
        json: Option<String>,
        #[clap(long, default_value_t = 3000)]
        timeout_ms: u64,
        #[clap(long)]
        simulate_delay_ms: Option<u64>,
        /// Record a versioned advisory-only model judgment bound to exact observation without minting proof
        #[clap(long)]
        advisory_only: bool,
        /// Optional override judge model identifier for advisory sensitivity recording
        #[clap(long)]
        judge_model_id: Option<String>,
        /// Optional override judge prompt hash for advisory sensitivity recording
        #[clap(long)]
        judge_prompt_hash: Option<String>,
        /// Optional judge rubric version for advisory sensitivity recording
        #[clap(long)]
        judge_rubric_version: Option<String>,
    },

    /// Aggregate repeated runs and compute bootstrap confidence interval
    Aggregate {
        #[clap(long)]
        plan_id: String,
        #[clap(long, default_value = "baseline")]
        baseline_variant: String,
        #[clap(long, default_value = "candidate")]
        candidate_variant: String,
        #[clap(long, default_value_t = 400)]
        iterations: usize,
        #[clap(long)]
        aggregate_id: Option<String>,
        #[clap(long)]
        baseline_aggregate_id: Option<String>,
        #[clap(long)]
        acknowledge_setting_drift: bool,
        /// Explicit comparability rationale when comparing across changed plan/policy versions
        #[clap(long)]
        comparability_decision: Option<String>,
        /// Embed a self-contained cryptographic portable snapshot proving equivalent scope
        #[clap(long)]
        embed_portable_snapshot: bool,
    },

    /// Promotion gate over aggregate statistics
    Gate {
        #[clap(long)]
        aggregate_id: String,
        #[clap(long, default_value_t = 5)]
        min_runs: u32,
        #[clap(long, default_value_t = 0.0)]
        max_regression: f64,
        #[clap(long)]
        mark_required: bool,
    },

    /// Deterministically bucket failures into actionable categories
    BucketFailures {
        #[clap(long)]
        plan_id: String,
        #[clap(long, default_value = "candidate")]
        variant: String,
        #[clap(long, value_enum, default_value_t = BucketMode::Deterministic)]
        mode: BucketMode,
        #[clap(long)]
        model_id: Option<String>,
        #[clap(long)]
        prompt_hash: Option<String>,
        #[clap(long, default_value_t = 0.0)]
        temperature: f32,
    },

    /// Propose a bounded, redacted, proposal-only regression scenario fixture from a JSON observation bundle (#2696)
    ProposeFixture {
        #[clap(long)]
        input_file: PathBuf,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum BucketMode {
    Deterministic,
    AgentAssisted,
}

/// Case partition isolating observed-failure regressions, synthetic adversarial probes,
/// and repair-independent frozen holdouts (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum EvalCasePartition {
    Regression,
    Adversarial,
    Holdout,
}

impl EvalCasePartition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Regression => "regression",
            Self::Adversarial => "adversarial",
            Self::Holdout => "holdout",
        }
    }
}

/// Explicit execution mode separating deterministic offline replay from nondeterministic
/// live reruns, repeated runs, and unknown external state (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum EvalExecutionMode {
    DeterministicOfflineReplay,
    NondeterministicLiveRerun,
    RepeatedRun,
    UnknownExternalState,
}

impl EvalExecutionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeterministicOfflineReplay => "deterministic_offline_replay",
            Self::NondeterministicLiveRerun => "nondeterministic_live_rerun",
            Self::RepeatedRun => "repeated_run",
            Self::UnknownExternalState => "unknown_external_state",
        }
    }
}

/// External dependency isolation mode for a recorded evaluation run (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum ExternalStateMode {
    MockedDeterministic,
    LiveExternal,
    UnknownExternal,
}

impl ExternalStateMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MockedDeterministic => "mocked_deterministic",
            Self::LiveExternal => "live_external",
            Self::UnknownExternal => "unknown_external",
        }
    }
}

/// Explicit three-valued advisory model grader verdict (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdvisoryVerdictLabel {
    Pass,
    Fail,
    Unknown,
}

/// Relationship between an advisory model judgment and the independent deterministic check (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeterministicDisagreementKind {
    AgreedPass,
    AgreedFail,
    JudgeFalsePositiveOverDeterministicFail,
    JudgeFalseNegativeOverDeterministicPass,
    JudgeUnknown,
    DeterministicNotObserved,
}

/// Versioned, strictly advisory model judgment bound to an exact run observation (#2696).
/// NEVER mints independent proof, NEVER overrides deterministic check failure, and NEVER authorizes promotion.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisoryModelJudgment {
    pub judgment_id: String,
    pub plan_id: String,
    pub run_id: String,
    pub observation_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_hash: Option<String>,
    pub judge_model_id: String,
    pub judge_prompt_hash: String,
    pub judge_rubric_version: String,
    pub verdict: AdvisoryVerdictLabel,
    pub explanation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic_criterion_passed: Option<bool>,
    pub disagreement: DeterministicDisagreementKind,
    pub advisory_only: bool,
    pub grants_independent_proof: bool,
    pub authorizes_promotion: bool,
    pub recorded_at: String,
    pub judgment_hash: String,
}

/// Sensitivity and disagreement summary across versioned advisory model graders (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdvisoryGraderSensitivitySummary {
    pub total_advisory_judgments: u32,
    pub unknown_judgments: u32,
    pub disagreements_with_deterministic: u32,
    pub judge_false_positives_over_deterministic_fail: u32,
    pub judge_false_negatives_over_deterministic_pass: u32,
    pub cross_grader_disagreement_runs: Vec<String>,
    pub judge_model_sensitive_runs: Vec<String>,
    pub judge_prompt_sensitive_runs: Vec<String>,
    pub grants_independent_proof: bool,
    pub authorizes_promotion: bool,
}

/// Summary of observed execution modes and replay/fidelity boundaries across an aggregate (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExecutionModeSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_execution_mode: Option<EvalExecutionMode>,
    pub deterministic_offline_replay_runs: u32,
    pub nondeterministic_live_rerun_runs: u32,
    pub repeated_runs: u32,
    pub unknown_external_state_runs: u32,
    pub unspecified_mode_runs: u32,
    pub mocked_external_state_runs: u32,
    pub live_external_state_runs: u32,
    pub unknown_external_state_mode_runs: u32,
    /// True ONLY when every active run declared `deterministic_offline_replay` with `mocked_deterministic` external state.
    pub claims_offline_determinism: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replay_fidelity_limits: Vec<String>,
}

/// Subject/revision/contract hash binding carried on an evaluation aggregate (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvalSubjectBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_subject_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_subject_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_suite_hash: Option<String>,
}

fn default_planned_slots() -> u32 {
    1
}

/// Protected case frozen on an [`EvalPlan`] before execution (#2495, #2696).
/// Opt-in: plans without `required_cases` preserve plain aggregate sampling workflows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequiredEvalCase {
    pub case_id: String,
    pub fixture_version: String,
    pub criterion_version: String,
    pub input_digest: String,
    #[serde(default = "default_planned_slots")]
    pub planned_slots: u32,
    #[serde(default)]
    pub independent_criterion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<EvalCasePartition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout_frozen_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_suite_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_failing_baseline: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalPlan {
    pub schema_version: String,
    pub kind: String,
    pub plan_id: String,
    pub task_set_id: String,
    pub task_refs: Vec<String>,
    pub runs_per_variant: u32,
    pub created_at: String,
    pub settings: EvalSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_cases: Vec<RequiredEvalCase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<EvalExecutionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_subject_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_subject_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_suite_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replay_fidelity_limits: Vec<String>,
    pub plan_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalSettings {
    pub agent_id: String,
    pub model_id: String,
    pub agent_version: String,
    pub prompt_hash: String,
    pub seed: u64,
    pub tool_versions: BTreeMap<String, String>,
    pub environment_fingerprint: BTreeMap<String, String>,
    pub judge_model_id: String,
    pub judge_prompt_hash: String,
    pub judge_timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceBundle {
    pub schema_version: String,
    pub kind: String,
    pub trace_id: String,
    pub run_id: String,
    pub event_count: usize,
    pub events: Vec<TraceEvent>,
    pub attachments: Vec<TraceAttachment>,
    pub trace_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEvent {
    pub ts_ms: u64,
    pub event_type: String,
    pub tool: Option<String>,
    pub token_in: Option<u64>,
    pub token_out: Option<u64>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceAttachment {
    pub kind: String,
    pub content_address: String,
    pub media_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JudgeOutcome {
    Judged,
    JudgeTimeout,
    MalformedInput,
    PendingJudgment,
    UnavailableEvidence,
}

fn default_legacy_verdict_outcome() -> JudgeOutcome {
    JudgeOutcome::Judged
}

fn default_judge_attempt() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvalVerdictHistoryEntry {
    pub judge_attempt: u32,
    pub verdict_id: String,
    pub verdict_ref: String,
    pub outcome: JudgeOutcome,
    pub timed_out: bool,
    pub success: bool,
    pub failure_reason: Option<String>,
    pub input_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_digest: Option<String>,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EvalObservationHistoryEntry {
    pub observation_digest: String,
    pub status: String,
    pub failure_reason: Option<String>,
    pub duration_ms: u64,
    pub cost_usd: Option<f64>,
    pub trace_bundle_ref: Option<String>,
    pub trace_hash: Option<String>,
    pub deterministic_criterion_passed: Option<bool>,
    pub verdict_ref: Option<String>,
    pub latest_judge_outcome: Option<JudgeOutcome>,
    pub superseded_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalRun {
    pub schema_version: String,
    pub kind: String,
    pub run_id: String,
    pub plan_id: String,
    pub variant: String,
    pub task_ref: String,
    pub attempt_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes_run_id: Option<String>,
    pub status: String,
    pub failure_reason: Option<String>,
    pub duration_ms: u64,
    pub cost_usd: Option<f64>,
    pub trace_bundle_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic_criterion_passed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<EvalExecutionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_state_mode: Option<ExternalStateMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compiler_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_suite_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout_frozen_digest: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub observation_digest: String,
    pub verdict_ref: Option<String>,
    #[serde(default)]
    pub latest_judge_outcome: Option<JudgeOutcome>,
    #[serde(default)]
    pub verdict_history: Vec<EvalVerdictHistoryEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisory_judgments: Vec<AdvisoryModelJudgment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observation_history: Vec<EvalObservationHistoryEntry>,
    pub ingested_at: String,
    pub run_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalVerdict {
    pub schema_version: String,
    pub kind: String,
    pub verdict_id: String,
    pub plan_id: String,
    pub run_id: String,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub task_ref: Option<String>,
    #[serde(default)]
    pub attempt_index: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_hash: Option<String>,
    #[serde(default = "default_judge_attempt")]
    pub judge_attempt: u32,
    #[serde(default)]
    pub supersedes_verdict_id: Option<String>,
    #[serde(default = "default_legacy_verdict_outcome")]
    pub outcome: JudgeOutcome,
    pub success: bool,
    pub explanation: String,
    pub failure_reason: Option<String>,
    pub reached_captcha: bool,
    pub impossible_task: bool,
    pub timed_out: bool,
    pub judge_model_id: String,
    pub judge_prompt_hash: String,
    pub input_digest: String,
    pub judged_at: String,
    pub verdict_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvalRunEvidenceRecord {
    pub variant: String,
    pub task_ref: String,
    pub slot_index: u32,
    pub attempt_index: u32,
    pub run_id: String,
    pub observation_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict_hash: Option<String>,
    pub outcome: JudgeOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic_criterion_passed: Option<bool>,
    pub effective_success: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by_run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequiredCaseVariantEvidence {
    pub status: String,
    pub expected_slots: u32,
    pub observed_slots: u32,
    pub passed_slots: u32,
    pub evidence_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequiredCaseEvaluation {
    pub case_id: String,
    pub fixture_version: String,
    pub criterion_version: String,
    pub input_digest: String,
    pub planned_slots: u32,
    pub independent_criterion: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<EvalCasePartition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout_frozen_digest: Option<String>,
    pub baseline: RequiredCaseVariantEvidence,
    pub candidate: RequiredCaseVariantEvidence,
    pub decision: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableEvalSnapshot {
    pub schema_version: String,
    pub plan: EvalPlan,
    pub runs: Vec<EvalRun>,
    pub verdicts: BTreeMap<String, EvalVerdict>,
    pub traces: BTreeMap<String, TraceBundle>,
    pub snapshot_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VariantEvalSummary {
    pub variant: String,
    pub expected_runs: u32,
    pub observed_runs: u32,
    pub missing_runs: u32,
    pub judged_runs: u32,
    pub judged_pass_runs: u32,
    pub judged_fail_runs: u32,
    pub timed_out_runs: u32,
    pub pending_runs: u32,
    pub malformed_input_runs: u32,
    pub unavailable_evidence_runs: u32,
    pub unresolved_runs: u32,
    pub prior_timeout_history_runs: u32,
    pub denominator_runs: u32,
    pub judged_success_rate: f64,
    pub complete_success_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalAggregate {
    pub schema_version: String,
    pub kind: String,
    pub aggregate_id: String,
    pub plan_id: String,
    pub plan_hash: String,
    pub baseline_variant: String,
    pub candidate_variant: String,
    pub baseline_n: u32,
    pub candidate_n: u32,
    #[serde(default)]
    pub baseline_judged_n: Option<u32>,
    #[serde(default)]
    pub candidate_judged_n: Option<u32>,
    #[serde(default)]
    pub baseline_coverage: Option<VariantEvalSummary>,
    #[serde(default)]
    pub candidate_coverage: Option<VariantEvalSummary>,
    #[serde(default)]
    pub unresolved_runs: Option<u32>,
    #[serde(default)]
    pub coverage_complete: Option<bool>,
    pub baseline_success_rate: f64,
    pub candidate_success_rate: f64,
    pub delta_success_rate: f64,
    pub ci_low: f64,
    pub ci_high: f64,
    pub bootstrap_iterations: usize,
    pub regression_flag: bool,
    pub judged_runs: u32,
    pub judge_timeout_failures: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_manifest: Option<Vec<EvalRunEvidenceRecord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_manifest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_case_results: Option<Vec<RequiredCaseEvaluation>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_cases_passed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparability_decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_mode_summary: Option<ExecutionModeSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_grader_sensitivity: Option<AdvisoryGraderSensitivitySummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_binding: Option<EvalSubjectBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portable_snapshot: Option<PortableEvalSnapshot>,
    pub computed_at: String,
    pub aggregate_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureBucketArtifact {
    pub schema_version: String,
    pub kind: String,
    pub plan_id: String,
    pub variant: String,
    pub mode: String,
    pub model_id: Option<String>,
    pub prompt_hash: Option<String>,
    pub temperature: f32,
    pub promotion_dependency_allowed: bool,
    pub total_failures: u32,
    pub buckets: Vec<FailureBucket>,
    pub computed_at: String,
    pub artifact_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureBucket {
    pub bucket_id: String,
    pub count: u32,
    pub sample_run_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EvalGateRequirement {
    schema_version: String,
    kind: String,
    aggregate_id: String,
    min_runs: u32,
    max_regression: f64,
    decision_at_mark: bool,
    marked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JudgeInput {
    #[serde(default)]
    success: Option<bool>,
    explanation: String,
    #[serde(default)]
    failure_reason: Option<String>,
    #[serde(default)]
    reached_captcha: bool,
    #[serde(default)]
    impossible_task: bool,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    unknown: bool,
}

fn trim_non_empty(opt: Option<String>) -> Option<String> {
    opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn resolve_advisory_verdict(input: &JudgeInput) -> Result<AdvisoryVerdictLabel, String> {
    if input.unknown {
        return Ok(AdvisoryVerdictLabel::Unknown);
    }
    if let Some(ref raw) = input.verdict {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "pass" | "passed" | "true" => Ok(AdvisoryVerdictLabel::Pass),
            "fail" | "failed" | "false" => Ok(AdvisoryVerdictLabel::Fail),
            "unknown" | "abstain" | "inconclusive" => Ok(AdvisoryVerdictLabel::Unknown),
            other => Err(format!(
                "EVAL_JUDGE_JSON_CONTRACT_ERROR: unsupported verdict '{other}'; expected pass|fail|unknown"
            )),
        };
    }
    match input.success {
        Some(true) => Ok(AdvisoryVerdictLabel::Pass),
        Some(false) => Ok(AdvisoryVerdictLabel::Fail),
        None => Err(
            "EVAL_JUDGE_JSON_CONTRACT_ERROR: judge payload must include 'success' or 'verdict' or 'unknown'"
                .to_string(),
        ),
    }
}

fn classify_deterministic_disagreement(
    verdict: AdvisoryVerdictLabel,
    deterministic_criterion_passed: Option<bool>,
) -> DeterministicDisagreementKind {
    match (verdict, deterministic_criterion_passed) {
        (AdvisoryVerdictLabel::Unknown, _) => DeterministicDisagreementKind::JudgeUnknown,
        (_, None) => DeterministicDisagreementKind::DeterministicNotObserved,
        (AdvisoryVerdictLabel::Pass, Some(true)) => DeterministicDisagreementKind::AgreedPass,
        (AdvisoryVerdictLabel::Fail, Some(false)) => DeterministicDisagreementKind::AgreedFail,
        (AdvisoryVerdictLabel::Pass, Some(false)) => {
            DeterministicDisagreementKind::JudgeFalsePositiveOverDeterministicFail
        }
        (AdvisoryVerdictLabel::Fail, Some(true)) => {
            DeterministicDisagreementKind::JudgeFalseNegativeOverDeterministicPass
        }
    }
}

fn validate_execution_and_external_state(
    execution_mode: Option<EvalExecutionMode>,
    external_state_mode: Option<ExternalStateMode>,
) -> Result<(), error::DecapodError> {
    if execution_mode == Some(EvalExecutionMode::DeterministicOfflineReplay)
        && matches!(
            external_state_mode,
            Some(ExternalStateMode::LiveExternal | ExternalStateMode::UnknownExternal)
        )
    {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_DETERMINISM_CLAIM_INVALID: execution_mode='deterministic_offline_replay' cannot pair with external_state_mode='{}'; live or unknown external state cannot silently claim offline determinism",
            external_state_mode.unwrap().as_str()
        )));
    }
    Ok(())
}

pub fn run_eval_cli(store: &Store, cli: EvalCli) -> Result<(), error::DecapodError> {
    match cli.command {
        EvalCommand::Plan {
            task_set_id,
            task_refs,
            runs_per_variant,
            model_id,
            agent_version,
            agent_id,
            prompt_hash,
            seed,
            tool_versions,
            env_fingerprint,
            judge_model_id,
            judge_prompt_hash,
            judge_timeout_ms,
            required_cases,
            required_cases_file,
            policy_version,
            execution_mode,
            subject_repo,
            baseline_revision,
            candidate_revision,
            baseline_subject_digest,
            candidate_subject_digest,
            policy_hash,
            compiler_hash,
            test_suite_hash,
            replay_fidelity_limits,
        } => {
            let tool_versions = parse_kv_pairs(&tool_versions, "--tool-version")?;
            let env_fingerprint = parse_kv_pairs(&env_fingerprint, "--env")?;
            let settings = EvalSettings {
                agent_id,
                model_id,
                agent_version,
                prompt_hash,
                seed,
                tool_versions,
                environment_fingerprint: env_fingerprint,
                judge_model_id,
                judge_prompt_hash,
                judge_timeout_ms,
            };

            let mut parsed_required_cases: Vec<RequiredEvalCase> = Vec::new();
            for spec in &required_cases {
                parsed_required_cases.push(parse_required_case_spec(spec)?);
            }
            if let Some(ref cases_file) = required_cases_file {
                let raw = fs::read_to_string(cases_file).map_err(error::DecapodError::IoError)?;
                let mut file_cases: Vec<RequiredEvalCase> =
                    serde_json::from_str(&raw).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "invalid --required-cases-file '{}': {}",
                            cases_file.display(),
                            e
                        ))
                    })?;
                parsed_required_cases.append(&mut file_cases);
            }
            validate_and_normalize_required_cases(&mut parsed_required_cases, runs_per_variant)?;

            let mut task_refs_sorted = task_refs;
            for req in &parsed_required_cases {
                task_refs_sorted.push(req.case_id.clone());
            }
            task_refs_sorted.sort();
            task_refs_sorted.dedup();

            let normalized_policy_version = trim_non_empty(policy_version);
            let normalized_subject_repo = trim_non_empty(subject_repo);
            let normalized_baseline_revision = trim_non_empty(baseline_revision);
            let normalized_candidate_revision = trim_non_empty(candidate_revision);
            let normalized_baseline_subject_digest = trim_non_empty(baseline_subject_digest);
            let normalized_candidate_subject_digest = trim_non_empty(candidate_subject_digest);
            let normalized_policy_hash = trim_non_empty(policy_hash);
            let normalized_compiler_hash = trim_non_empty(compiler_hash);
            let normalized_test_suite_hash = trim_non_empty(test_suite_hash);
            let mut normalized_fidelity_limits: Vec<String> = replay_fidelity_limits
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            normalized_fidelity_limits.sort();
            normalized_fidelity_limits.dedup();

            let mut plan = EvalPlan {
                schema_version: "1.0.0".to_string(),
                kind: "EVAL_PLAN".to_string(),
                plan_id: String::new(),
                task_set_id,
                task_refs: task_refs_sorted,
                runs_per_variant,
                created_at: time::now_epoch_z(),
                settings,
                required_cases: parsed_required_cases,
                policy_version: normalized_policy_version,
                execution_mode,
                subject_repo: normalized_subject_repo,
                baseline_revision: normalized_baseline_revision,
                candidate_revision: normalized_candidate_revision,
                baseline_subject_digest: normalized_baseline_subject_digest,
                candidate_subject_digest: normalized_candidate_subject_digest,
                policy_hash: normalized_policy_hash,
                compiler_hash: normalized_compiler_hash,
                test_suite_hash: normalized_test_suite_hash,
                replay_fidelity_limits: normalized_fidelity_limits,
                plan_hash: String::new(),
            };
            plan.schema_version = if plan_has_extended_contract_fields(&plan) {
                "2.1.0".to_string()
            } else if !plan.required_cases.is_empty() || plan.policy_version.is_some() {
                "2.0.0".to_string()
            } else {
                "1.0.0".to_string()
            };
            let plan_hash = recompute_plan_hash(&plan)?;
            let plan_id = format!("P_{}", plan_hash[..12].to_uppercase());
            plan.plan_id = plan_id.clone();
            plan.plan_hash = plan_hash;

            let path = write_json(eval_plan_path(store, &plan_id), &plan)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.plan",
                    "status": "ok",
                    "plan_id": plan.plan_id,
                    "plan_hash": plan.plan_hash,
                    "required_cases_count": plan.required_cases.len(),
                    "policy_version": plan.policy_version,
                    "execution_mode": plan.execution_mode,
                    "subject_repo": plan.subject_repo,
                    "baseline_revision": plan.baseline_revision,
                    "candidate_revision": plan.candidate_revision,
                    "policy_hash": plan.policy_hash,
                    "compiler_hash": plan.compiler_hash,
                    "test_suite_hash": plan.test_suite_hash,
                    "path": path,
                }))
                .unwrap()
            );
        }
        EvalCommand::IngestRun {
            plan_id,
            run_id,
            variant,
            task_ref,
            attempt_index,
            status,
            failure_reason,
            duration_ms,
            cost_usd,
            trace_file,
            trace_id,
            slot_index,
            supersedes_run_id,
            deterministic_criterion_passed,
            fixture_version,
            criterion_version,
            input_digest,
            execution_mode,
            external_state_mode,
            subject_repo,
            subject_revision,
            subject_digest,
            policy_hash,
            compiler_hash,
            test_suite_hash,
            holdout_frozen_digest,
        } => {
            let plan = load_plan(store, &plan_id)?;
            let status = normalize_status(&status)?;
            validate_execution_and_external_state(execution_mode, external_state_mode)?;

            // Fail-closed execution mode enforcement: a nondeterministic live rerun or unknown
            // external state cannot silently satisfy a plan requiring deterministic offline replay.
            if plan.execution_mode == Some(EvalExecutionMode::DeterministicOfflineReplay)
                && matches!(
                    execution_mode,
                    Some(
                        EvalExecutionMode::NondeterministicLiveRerun
                            | EvalExecutionMode::UnknownExternalState
                    )
                )
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_EXECUTION_MODE_MISMATCH: plan '{}' requires deterministic_offline_replay, but run '{}' declared '{}'",
                    plan.plan_id,
                    run_id,
                    execution_mode.unwrap().as_str()
                )));
            }
            if plan.execution_mode == Some(EvalExecutionMode::DeterministicOfflineReplay)
                && matches!(
                    external_state_mode,
                    Some(ExternalStateMode::LiveExternal | ExternalStateMode::UnknownExternal)
                )
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_DETERMINISM_CLAIM_INVALID: plan '{}' requires deterministic_offline_replay with mocked external state, but run '{}' declared '{}'",
                    plan.plan_id,
                    run_id,
                    external_state_mode.unwrap().as_str()
                )));
            }

            let subject_repo = trim_non_empty(subject_repo);
            let subject_revision = trim_non_empty(subject_revision);
            let subject_digest = trim_non_empty(subject_digest);
            let policy_hash = trim_non_empty(policy_hash);
            let compiler_hash = trim_non_empty(compiler_hash);
            let test_suite_hash = trim_non_empty(test_suite_hash);
            let holdout_frozen_digest = trim_non_empty(holdout_frozen_digest);

            // Exact (repo, revision, subject_digest) fail-closed binding when pinned on plan.
            if let Some(ref expected_repo) = plan.subject_repo
                && subject_repo.as_deref() != Some(expected_repo.as_str())
            {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_SUBJECT_BINDING_MISMATCH: run '{}' subject_repo {:?} != plan subject_repo '{}'",
                    run_id, subject_repo, expected_repo
                )));
            }
            if variant == "baseline" {
                if let Some(ref expected_rev) = plan.baseline_revision
                    && subject_revision.as_deref() != Some(expected_rev.as_str())
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_SUBJECT_BINDING_MISMATCH: baseline run '{}' subject_revision {:?} != plan baseline_revision '{}'",
                        run_id, subject_revision, expected_rev
                    )));
                }
                if let Some(ref expected_dig) = plan.baseline_subject_digest
                    && subject_digest.as_deref() != Some(expected_dig.as_str())
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_SUBJECT_BINDING_MISMATCH: baseline run '{}' subject_digest {:?} != plan baseline_subject_digest '{}'",
                        run_id, subject_digest, expected_dig
                    )));
                }
            } else if variant == "candidate" {
                if let Some(ref expected_rev) = plan.candidate_revision
                    && subject_revision.as_deref() != Some(expected_rev.as_str())
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_SUBJECT_BINDING_MISMATCH: candidate run '{}' subject_revision {:?} != plan candidate_revision '{}'",
                        run_id, subject_revision, expected_rev
                    )));
                }
                if let Some(ref expected_dig) = plan.candidate_subject_digest
                    && subject_digest.as_deref() != Some(expected_dig.as_str())
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_SUBJECT_BINDING_MISMATCH: candidate run '{}' subject_digest {:?} != plan candidate_subject_digest '{}'",
                        run_id, subject_digest, expected_dig
                    )));
                }
            }

            let mut resolved_slot_index = slot_index;
            if let Some(ref prev_run_id) = supersedes_run_id {
                if prev_run_id == &run_id {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_RETRY_SELF_SUPERSESSION: run '{}' cannot supersede itself",
                        run_id
                    )));
                }
                let prev = load_run(store, prev_run_id)?;
                if prev.plan_id != plan.plan_id
                    || prev.variant != variant
                    || prev.task_ref != task_ref
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_RETRY_IDENTITY_MISMATCH: superseded run '{}' belongs to (plan={}, variant={}, task_ref={}), not (plan={}, variant={}, task_ref={})",
                        prev_run_id,
                        prev.plan_id,
                        prev.variant,
                        prev.task_ref,
                        plan.plan_id,
                        variant,
                        task_ref,
                    )));
                }
                let prev_slot = effective_slot(&prev);
                if let Some(explicit_slot) = resolved_slot_index
                    && explicit_slot != prev_slot
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_RETRY_SLOT_MISMATCH: retry run '{}' declared slot_index={} which differs from superseded run '{}' slot {}",
                        run_id, explicit_slot, prev_run_id, prev_slot
                    )));
                }
                resolved_slot_index = Some(prev_slot);
            }
            if let Some(s) = resolved_slot_index
                && s == 0
            {
                return Err(error::DecapodError::ValidationError(
                    "slot_index must be >= 1".to_string(),
                ));
            }

            let parsed_trace: Option<(String, TraceBundle)> = if let Some(trace_file) = trace_file {
                let trace_seed =
                    fs::read_to_string(&trace_file).map_err(error::DecapodError::IoError)?;
                let trace_payload: serde_json::Value =
                    serde_json::from_str(&trace_seed).map_err(|e| {
                        error::DecapodError::ValidationError(format!(
                            "invalid trace JSON '{}': {}",
                            trace_file.display(),
                            e
                        ))
                    })?;
                let mut events = Vec::new();
                if let Some(raw_events) = trace_payload.get("events").and_then(|v| v.as_array()) {
                    for ev in raw_events {
                        events.push(TraceEvent {
                            ts_ms: ev.get("ts_ms").and_then(|v| v.as_u64()).unwrap_or(0),
                            event_type: ev
                                .get("event_type")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown")
                                .to_string(),
                            tool: ev
                                .get("tool")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string()),
                            token_in: ev.get("token_in").and_then(|v| v.as_u64()),
                            token_out: ev.get("token_out").and_then(|v| v.as_u64()),
                            detail: ev
                                .get("detail")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string()),
                        });
                    }
                }
                let mut attachments = Vec::new();
                if let Some(raw_atts) = trace_payload.get("attachments").and_then(|v| v.as_array())
                {
                    for a in raw_atts {
                        if let Some(addr) = a.get("content_address").and_then(|v| v.as_str()) {
                            attachments.push(TraceAttachment {
                                kind: a
                                    .get("kind")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("artifact")
                                    .to_string(),
                                content_address: addr.to_string(),
                                media_type: a
                                    .get("media_type")
                                    .and_then(|v| v.as_str())
                                    .map(|s| s.to_string()),
                            });
                        }
                    }
                }

                let resolved_trace_id = trace_id.unwrap_or_else(|| format!("T_{run_id}"));
                let mut trace = TraceBundle {
                    schema_version: "1.0.0".to_string(),
                    kind: "TRACE_BUNDLE".to_string(),
                    trace_id: resolved_trace_id.clone(),
                    run_id: run_id.clone(),
                    event_count: events.len(),
                    events,
                    attachments,
                    trace_hash: String::new(),
                };
                trace.trace_hash = hash_json(&serde_json::to_value(&trace).unwrap())?;
                Some((resolved_trace_id, trace))
            } else {
                None
            };

            let trace_hash = parsed_trace.as_ref().map(|(_, t)| t.trace_hash.clone());
            let mut candidate_run = EvalRun {
                schema_version: "2.0.0".to_string(),
                kind: "EVAL_RUN".to_string(),
                run_id: run_id.clone(),
                plan_id: plan.plan_id.clone(),
                variant: variant.clone(),
                task_ref: task_ref.clone(),
                attempt_index,
                slot_index: resolved_slot_index,
                supersedes_run_id: supersedes_run_id.clone(),
                status: status.clone(),
                failure_reason: failure_reason.clone(),
                duration_ms,
                cost_usd,
                trace_bundle_ref: None,
                trace_hash: trace_hash.clone(),
                deterministic_criterion_passed,
                fixture_version: fixture_version.clone(),
                criterion_version: criterion_version.clone(),
                input_digest: input_digest.clone(),
                execution_mode,
                external_state_mode,
                subject_repo: subject_repo.clone(),
                subject_revision: subject_revision.clone(),
                subject_digest: subject_digest.clone(),
                policy_hash: policy_hash.clone(),
                compiler_hash: compiler_hash.clone(),
                test_suite_hash: test_suite_hash.clone(),
                holdout_frozen_digest: holdout_frozen_digest.clone(),
                observation_digest: String::new(),
                verdict_ref: None,
                latest_judge_outcome: None,
                verdict_history: Vec::new(),
                advisory_judgments: Vec::new(),
                observation_history: Vec::new(),
                ingested_at: String::new(),
                run_hash: String::new(),
            };
            let new_obs_digest = compute_observation_digest(&candidate_run)?;

            let existing_run_path = eval_run_path(store, &run_id);
            let mut idempotent_replay = false;
            let mut observation_changed = false;
            let mut verdict_invalidated = false;

            let (
                preserved_verdict_ref,
                preserved_outcome,
                preserved_history,
                preserved_advisory_judgments,
                preserved_obs_history,
                preserved_ingested_at,
                preserved_trace_ref,
            ) = if existing_run_path.exists() {
                let existing = load_run(store, &run_id)?;
                if existing.plan_id != plan.plan_id
                    || existing.variant != variant
                    || existing.task_ref != task_ref
                    || existing.attempt_index != attempt_index
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_RUN_IDENTITY_CONFLICT: run '{}' already exists for (plan={}, variant={}, task_ref={}, attempt={}) and cannot be reassigned to (plan={}, variant={}, task_ref={}, attempt={})",
                        run_id,
                        existing.plan_id,
                        existing.variant,
                        existing.task_ref,
                        existing.attempt_index,
                        plan.plan_id,
                        variant,
                        task_ref,
                        attempt_index,
                    )));
                }
                let existing_obs_digest = effective_observation_digest(&existing)?;
                if existing_obs_digest == new_obs_digest {
                    idempotent_replay = true;
                    (
                        existing.verdict_ref,
                        existing.latest_judge_outcome,
                        existing.verdict_history,
                        existing.advisory_judgments,
                        existing.observation_history,
                        Some(existing.ingested_at),
                        existing.trace_bundle_ref,
                    )
                } else {
                    // Materially changed observation under the same logical slot MUST NOT
                    // inherit the prior verdict. Preserve historical observation, verdict,
                    // and advisory judgment history while detaching the active verdict until freshly judged (#2495).
                    observation_changed = true;
                    verdict_invalidated =
                        existing.verdict_ref.is_some() || existing.latest_judge_outcome.is_some();
                    let mut obs_history = existing.observation_history;
                    obs_history.push(EvalObservationHistoryEntry {
                        observation_digest: existing_obs_digest,
                        status: existing.status,
                        failure_reason: existing.failure_reason,
                        duration_ms: existing.duration_ms,
                        cost_usd: existing.cost_usd,
                        trace_bundle_ref: existing.trace_bundle_ref,
                        trace_hash: existing.trace_hash,
                        deterministic_criterion_passed: existing.deterministic_criterion_passed,
                        verdict_ref: existing.verdict_ref,
                        latest_judge_outcome: existing.latest_judge_outcome,
                        superseded_at: time::now_epoch_z(),
                    });
                    (
                        None,
                        Some(JudgeOutcome::PendingJudgment),
                        existing.verdict_history,
                        existing.advisory_judgments,
                        obs_history,
                        Some(existing.ingested_at),
                        None,
                    )
                }
            } else {
                (None, None, Vec::new(), Vec::new(), Vec::new(), None, None)
            };

            let trace_bundle_ref = if let Some((resolved_trace_id, trace)) = parsed_trace {
                if idempotent_replay
                    && let Some(ref existing_trace_path) = preserved_trace_ref
                    && Path::new(existing_trace_path).exists()
                {
                    Some(existing_trace_path.clone())
                } else if observation_changed {
                    let versioned_id = format!("{resolved_trace_id}__{}", &trace.trace_hash[..12]);
                    let trace_path = write_json(eval_trace_path(store, &versioned_id), &trace)?;
                    Some(trace_path)
                } else {
                    let trace_path =
                        write_json(eval_trace_path(store, &resolved_trace_id), &trace)?;
                    Some(trace_path)
                }
            } else if idempotent_replay {
                preserved_trace_ref
            } else {
                None
            };

            candidate_run.trace_bundle_ref = trace_bundle_ref;
            candidate_run.observation_digest = new_obs_digest.clone();
            candidate_run.verdict_ref = preserved_verdict_ref;
            candidate_run.latest_judge_outcome = preserved_outcome;
            candidate_run.verdict_history = preserved_history;
            candidate_run.advisory_judgments = preserved_advisory_judgments;
            candidate_run.observation_history = preserved_obs_history;
            candidate_run.ingested_at = preserved_ingested_at.unwrap_or_else(time::now_epoch_z);
            candidate_run.run_hash = hash_json(&serde_json::to_value(&candidate_run).unwrap())?;

            let path = write_json(existing_run_path, &candidate_run)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.ingest-run",
                    "status": "ok",
                    "path": path,
                    "run_id": run_id,
                    "run_hash": candidate_run.run_hash,
                    "observation_digest": new_obs_digest,
                    "trace_hash": candidate_run.trace_hash,
                    "idempotent_replay": idempotent_replay,
                    "observation_changed": observation_changed,
                    "verdict_invalidated": verdict_invalidated,
                }))
                .unwrap()
            );
        }
        EvalCommand::Judge {
            plan_id,
            run_id,
            json_file,
            json,
            timeout_ms,
            simulate_delay_ms,
            advisory_only,
            judge_model_id,
            judge_prompt_hash,
            judge_rubric_version,
        } => {
            let plan = load_plan(store, &plan_id)?;
            let mut run = load_run(store, &run_id)?;
            if run.plan_id != plan.plan_id {
                return Err(error::DecapodError::ValidationError(format!(
                    "run '{}' belongs to plan '{}', not '{}'",
                    run_id, run.plan_id, plan.plan_id
                )));
            }
            if !verify_trace_for_run(&run) {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_EVIDENCE_UNAVAILABLE: trace bundle for run '{}' is missing or failed integrity verification",
                    run_id
                )));
            }
            let current_obs_digest = effective_observation_digest(&run)?;
            if run.observation_digest.is_empty() {
                run.observation_digest = current_obs_digest.clone();
            }

            if advisory_only {
                if let Some(delay_ms) = simulate_delay_ms
                    && delay_ms > timeout_ms
                {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_JUDGE_TIMEOUT: advisory judge execution exceeded timeout ({delay_ms}ms > {timeout_ms}ms)"
                    )));
                }
                let payload_text = match (json_file, json) {
                    (Some(path), None) => {
                        fs::read_to_string(&path).map_err(error::DecapodError::IoError)?
                    }
                    (None, Some(raw)) => raw,
                    (Some(_), Some(_)) => {
                        return Err(error::DecapodError::ValidationError(
                            "provide either --json-file or --json, not both".to_string(),
                        ));
                    }
                    (None, None) => {
                        return Err(error::DecapodError::ValidationError(
                            "judge requires --json-file or --json input".to_string(),
                        ));
                    }
                };
                let parsed_input = serde_json::from_str::<JudgeInput>(&payload_text)
                    .map_err(|e| {
                        format!("EVAL_JUDGE_JSON_CONTRACT_ERROR: malformed judge JSON: {e}")
                    })
                    .and_then(|input| {
                        if input.explanation.trim().is_empty() {
                            Err(
                                "EVAL_JUDGE_JSON_CONTRACT_ERROR: explanation must be non-empty"
                                    .to_string(),
                            )
                        } else {
                            let label = resolve_advisory_verdict(&input)?;
                            Ok((input, label))
                        }
                    })
                    .map_err(error::DecapodError::ValidationError)?;
                let (input, verdict_label) = parsed_input;
                let effective_model = trim_non_empty(judge_model_id)
                    .unwrap_or_else(|| plan.settings.judge_model_id.clone());
                let effective_prompt = trim_non_empty(judge_prompt_hash)
                    .unwrap_or_else(|| plan.settings.judge_prompt_hash.clone());
                let effective_rubric =
                    trim_non_empty(judge_rubric_version).unwrap_or_else(|| "v1".to_string());
                let (judgment, idempotent_replay) = record_advisory_judgment(
                    store,
                    &plan.plan_id,
                    &run_id,
                    &effective_model,
                    &effective_prompt,
                    &effective_rubric,
                    verdict_label,
                    &input.explanation,
                    input.failure_reason,
                )?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "cmd": "eval.judge",
                        "status": "ok",
                        "advisory_only": true,
                        "grants_independent_proof": false,
                        "authorizes_promotion": false,
                        "judgment_id": judgment.judgment_id,
                        "observation_digest": judgment.observation_digest,
                        "judge_model_id": judgment.judge_model_id,
                        "judge_prompt_hash": judgment.judge_prompt_hash,
                        "judge_rubric_version": judgment.judge_rubric_version,
                        "verdict": judgment.verdict,
                        "disagreement": judgment.disagreement,
                        "idempotent_replay": idempotent_replay,
                    }))
                    .unwrap()
                );
                return Ok(());
            }

            let judge_attempt = (run.verdict_history.len() as u32) + 1;
            let supersedes_verdict_id = run.verdict_history.last().map(|h| h.verdict_id.clone());

            if let Some(delay_ms) = simulate_delay_ms {
                if delay_ms > timeout_ms {
                    let failure_reason = format!("judge_timeout: {delay_ms}ms > {timeout_ms}ms");
                    let explanation =
                        format!("Judge execution exceeded timeout ({delay_ms}ms > {timeout_ms}ms)");
                    let input_digest = hash_bytes(
                        format!(
                            "timeout:{plan_id}:{run_id}:{current_obs_digest}:{delay_ms}:{timeout_ms}"
                        )
                        .as_bytes(),
                    );
                    let recorded_at = time::now_epoch_z();
                    let mut verdict = EvalVerdict {
                        schema_version: "2.0.0".to_string(),
                        kind: "EVAL_VERDICT".to_string(),
                        verdict_id: format!("V_{run_id}_A{judge_attempt}"),
                        plan_id: plan.plan_id,
                        run_id: run_id.clone(),
                        variant: Some(run.variant.clone()),
                        task_ref: Some(run.task_ref.clone()),
                        attempt_index: Some(run.attempt_index),
                        observation_digest: Some(current_obs_digest.clone()),
                        trace_hash: run.trace_hash.clone(),
                        judge_attempt,
                        supersedes_verdict_id,
                        outcome: JudgeOutcome::JudgeTimeout,
                        success: false,
                        explanation,
                        failure_reason: Some(failure_reason.clone()),
                        reached_captcha: false,
                        impossible_task: false,
                        timed_out: true,
                        judge_model_id: plan.settings.judge_model_id,
                        judge_prompt_hash: plan.settings.judge_prompt_hash,
                        input_digest: input_digest.clone(),
                        judged_at: recorded_at.clone(),
                        verdict_hash: String::new(),
                    };
                    verdict.verdict_hash = hash_json(&serde_json::to_value(&verdict).unwrap())?;

                    let history_path = write_json(
                        eval_verdict_history_path(store, &run_id, judge_attempt),
                        &verdict,
                    )?;
                    let verdict_path = write_json(eval_verdict_path(store, &run_id), &verdict)?;
                    run.verdict_history.push(EvalVerdictHistoryEntry {
                        judge_attempt,
                        verdict_id: verdict.verdict_id.clone(),
                        verdict_ref: history_path,
                        outcome: JudgeOutcome::JudgeTimeout,
                        timed_out: true,
                        success: false,
                        failure_reason: Some(failure_reason),
                        input_digest,
                        observation_digest: Some(current_obs_digest),
                        recorded_at,
                    });
                    run.verdict_ref = Some(verdict_path);
                    run.latest_judge_outcome = Some(JudgeOutcome::JudgeTimeout);
                    run.run_hash = String::new();
                    run.run_hash = hash_json(&serde_json::to_value(&run).unwrap())?;
                    write_json(eval_run_path(store, &run_id), &run)?;

                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_JUDGE_TIMEOUT: judge execution exceeded timeout ({delay_ms}ms > {timeout_ms}ms)"
                    )));
                }
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }

            let payload_text = match (json_file, json) {
                (Some(path), None) => {
                    fs::read_to_string(&path).map_err(error::DecapodError::IoError)?
                }
                (None, Some(raw)) => raw,
                (Some(_), Some(_)) => {
                    return Err(error::DecapodError::ValidationError(
                        "provide either --json-file or --json, not both".to_string(),
                    ));
                }
                (None, None) => {
                    return Err(error::DecapodError::ValidationError(
                        "judge requires --json-file or --json input".to_string(),
                    ));
                }
            };

            let input_digest = compute_judge_input_digest(&current_obs_digest, &payload_text)?;
            let parsed_input = serde_json::from_str::<JudgeInput>(&payload_text)
                .map_err(|e| format!("EVAL_JUDGE_JSON_CONTRACT_ERROR: malformed judge JSON: {e}"))
                .and_then(|input| {
                    if input.explanation.trim().is_empty() {
                        Err(
                            "EVAL_JUDGE_JSON_CONTRACT_ERROR: explanation must be non-empty"
                                .to_string(),
                        )
                    } else if input.unknown
                        || input
                            .verdict
                            .as_deref()
                            .is_some_and(|v| v.eq_ignore_ascii_case("unknown"))
                    {
                        Err(
                            "EVAL_JUDGE_UNKNOWN_NOT_PROOF: unknown model judgment cannot mint a passing verdict; use --advisory-only to record advisory unknown judgments"
                                .to_string(),
                        )
                    } else if input.success.is_none() {
                        Err(
                            "EVAL_JUDGE_JSON_CONTRACT_ERROR: malformed judge JSON: missing field `success`"
                                .to_string(),
                        )
                    } else {
                        Ok(input)
                    }
                });

            let input = match parsed_input {
                Ok(valid) => valid,
                Err(contract_err) => {
                    let recorded_at = time::now_epoch_z();
                    let mut verdict = EvalVerdict {
                        schema_version: "2.0.0".to_string(),
                        kind: "EVAL_VERDICT".to_string(),
                        verdict_id: format!("V_{run_id}_A{judge_attempt}"),
                        plan_id: plan.plan_id,
                        run_id: run_id.clone(),
                        variant: Some(run.variant.clone()),
                        task_ref: Some(run.task_ref.clone()),
                        attempt_index: Some(run.attempt_index),
                        observation_digest: Some(current_obs_digest.clone()),
                        trace_hash: run.trace_hash.clone(),
                        judge_attempt,
                        supersedes_verdict_id,
                        outcome: JudgeOutcome::MalformedInput,
                        success: false,
                        explanation: contract_err.clone(),
                        failure_reason: Some("malformed_judge_input".to_string()),
                        reached_captcha: false,
                        impossible_task: false,
                        timed_out: false,
                        judge_model_id: plan.settings.judge_model_id,
                        judge_prompt_hash: plan.settings.judge_prompt_hash,
                        input_digest: input_digest.clone(),
                        judged_at: recorded_at.clone(),
                        verdict_hash: String::new(),
                    };
                    verdict.verdict_hash = hash_json(&serde_json::to_value(&verdict).unwrap())?;

                    let history_path = write_json(
                        eval_verdict_history_path(store, &run_id, judge_attempt),
                        &verdict,
                    )?;
                    let verdict_path = write_json(eval_verdict_path(store, &run_id), &verdict)?;
                    run.verdict_history.push(EvalVerdictHistoryEntry {
                        judge_attempt,
                        verdict_id: verdict.verdict_id.clone(),
                        verdict_ref: history_path,
                        outcome: JudgeOutcome::MalformedInput,
                        timed_out: false,
                        success: false,
                        failure_reason: Some("malformed_judge_input".to_string()),
                        input_digest,
                        observation_digest: Some(current_obs_digest),
                        recorded_at,
                    });
                    run.verdict_ref = Some(verdict_path);
                    run.latest_judge_outcome = Some(JudgeOutcome::MalformedInput);
                    run.run_hash = String::new();
                    run.run_hash = hash_json(&serde_json::to_value(&run).unwrap())?;
                    write_json(eval_run_path(store, &run_id), &run)?;
                    return Err(error::DecapodError::ValidationError(contract_err));
                }
            };

            let input_success = input.success.unwrap_or(false);
            // Idempotent replay requires an active, observation-bound verdict matching the exact
            // current observation_digest, trace_hash, and judge payload digest (#2495).
            if let Some(last) = run.verdict_history.last()
                && last.outcome == JudgeOutcome::Judged
                && last.observation_digest.as_deref() == Some(current_obs_digest.as_str())
                && last.input_digest == input_digest
                && last.success == input_success
                && let Some(existing_path) = run.verdict_ref.as_deref()
                && let Ok(existing_verdict) =
                    load_json::<EvalVerdict>(PathBuf::from(existing_path), "EVAL_VERDICT")
                && verdict_matches_run(&existing_verdict, &run)
            {
                let prior_timeouts = run
                    .verdict_history
                    .iter()
                    .filter(|h| h.outcome == JudgeOutcome::JudgeTimeout || h.timed_out)
                    .count() as u32;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "cmd": "eval.judge",
                        "status": "ok",
                        "verdict_id": last.verdict_id,
                        "path": existing_path,
                        "outcome": "judged",
                        "judge_attempt": last.judge_attempt,
                        "observation_digest": current_obs_digest,
                        "prior_timeout_attempts": prior_timeouts,
                        "idempotent_replay": true,
                        "timed_out": false,
                    }))
                    .unwrap()
                );
                return Ok(());
            }

            let timed_out = false;
            let recorded_at = time::now_epoch_z();
            let mut verdict = EvalVerdict {
                schema_version: "2.0.0".to_string(),
                kind: "EVAL_VERDICT".to_string(),
                verdict_id: format!("V_{run_id}_A{judge_attempt}"),
                plan_id: plan.plan_id,
                run_id: run_id.clone(),
                variant: Some(run.variant.clone()),
                task_ref: Some(run.task_ref.clone()),
                attempt_index: Some(run.attempt_index),
                observation_digest: Some(current_obs_digest.clone()),
                trace_hash: run.trace_hash.clone(),
                judge_attempt,
                supersedes_verdict_id,
                outcome: JudgeOutcome::Judged,
                success: input_success,
                explanation: input.explanation,
                failure_reason: input.failure_reason.clone(),
                reached_captcha: input.reached_captcha,
                impossible_task: input.impossible_task,
                timed_out,
                judge_model_id: plan.settings.judge_model_id,
                judge_prompt_hash: plan.settings.judge_prompt_hash,
                input_digest: input_digest.clone(),
                judged_at: recorded_at.clone(),
                verdict_hash: String::new(),
            };
            verdict.verdict_hash = hash_json(&serde_json::to_value(&verdict).unwrap())?;

            let history_path = write_json(
                eval_verdict_history_path(store, &run_id, judge_attempt),
                &verdict,
            )?;
            let verdict_path = write_json(eval_verdict_path(store, &run_id), &verdict)?;
            run.verdict_history.push(EvalVerdictHistoryEntry {
                judge_attempt,
                verdict_id: verdict.verdict_id.clone(),
                verdict_ref: history_path,
                outcome: JudgeOutcome::Judged,
                timed_out: false,
                success: input_success,
                failure_reason: input.failure_reason,
                input_digest,
                observation_digest: Some(current_obs_digest.clone()),
                recorded_at,
            });
            run.verdict_ref = Some(verdict_path.clone());
            run.latest_judge_outcome = Some(JudgeOutcome::Judged);
            run.run_hash = String::new();
            run.run_hash = hash_json(&serde_json::to_value(&run).unwrap())?;
            write_json(eval_run_path(store, &run_id), &run)?;

            let prior_timeouts = run
                .verdict_history
                .iter()
                .filter(|h| h.outcome == JudgeOutcome::JudgeTimeout || h.timed_out)
                .count() as u32;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.judge",
                    "status": "ok",
                    "verdict_id": verdict.verdict_id,
                    "path": verdict_path,
                    "outcome": "judged",
                    "judge_attempt": judge_attempt,
                    "observation_digest": current_obs_digest,
                    "prior_timeout_attempts": prior_timeouts,
                    "idempotent_replay": false,
                    "timed_out": false,
                }))
                .unwrap()
            );
        }
        EvalCommand::Aggregate {
            plan_id,
            baseline_variant,
            candidate_variant,
            iterations,
            aggregate_id,
            baseline_aggregate_id,
            acknowledge_setting_drift,
            comparability_decision,
            embed_portable_snapshot,
        } => {
            let plan = load_plan(store, &plan_id)?;
            let runs = load_all_runs_for_plan_from_store_root(&store.root, &plan_id)?;

            let (baseline_cov, baseline_scores, baseline_manifest) =
                evaluate_variant_coverage_with_manifest(
                    &store.root,
                    &plan,
                    &runs,
                    &baseline_variant,
                );
            let (candidate_cov, candidate_scores, candidate_manifest) =
                evaluate_variant_coverage_with_manifest(
                    &store.root,
                    &plan,
                    &runs,
                    &candidate_variant,
                );

            if baseline_cov.observed_runs == 0 && candidate_cov.observed_runs == 0 {
                return Err(error::DecapodError::ValidationError(format!(
                    "aggregate requires observed runs for both variants (baseline_observed={}, candidate_observed={})",
                    baseline_cov.observed_runs, candidate_cov.observed_runs
                )));
            }

            let normalized_comparability_decision = comparability_decision
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty());

            if let Some(base_agg_id) = baseline_aggregate_id {
                let base = load_aggregate(store, &base_agg_id)?;
                if base.plan_hash != plan.plan_hash {
                    if !acknowledge_setting_drift {
                        return Err(error::DecapodError::ValidationError(format!(
                            "EVAL_SETTINGS_MISMATCH: baseline aggregate '{}' has different plan hash ({} != {}). Use --acknowledge-setting-drift (and --comparability-decision for versioned policy changes) to force comparison.",
                            base_agg_id, base.plan_hash, plan.plan_hash
                        )));
                    }
                    let base_plan_opt = load_plan_from_store_root(&store.root, &base.plan_id).ok();
                    let policy_or_required_managed = !plan.required_cases.is_empty()
                        || plan.policy_version.is_some()
                        || base_plan_opt.as_ref().is_some_and(|bp| {
                            !bp.required_cases.is_empty() || bp.policy_version.is_some()
                        });
                    if policy_or_required_managed {
                        if let Some(ref bp) = base_plan_opt {
                            let oracle_or_cases_changed = bp.required_cases != plan.required_cases
                                || bp.settings.judge_prompt_hash != plan.settings.judge_prompt_hash
                                || bp.settings.judge_model_id != plan.settings.judge_model_id;
                            if oracle_or_cases_changed && bp.policy_version == plan.policy_version {
                                return Err(error::DecapodError::ValidationError(format!(
                                    "EVAL_POLICY_VERSION_BUMP_REQUIRED: oracle or required-case definition changed between plan '{}' and '{}' without advancing --policy-version (both {:?})",
                                    bp.plan_id, plan.plan_id, plan.policy_version
                                )));
                            }
                        }
                        if normalized_comparability_decision.is_none() {
                            return Err(error::DecapodError::ValidationError(format!(
                                "EVAL_COMPARABILITY_DECISION_REQUIRED: comparing across changed policy/oracle plans ('{}' vs '{}') requires an explicit --comparability-decision",
                                base.plan_id, plan.plan_id
                            )));
                        }
                    }
                }
            }

            let mut evidence_manifest = baseline_manifest;
            if baseline_variant != candidate_variant {
                evidence_manifest.extend(candidate_manifest);
            }
            sort_evidence_manifest(&mut evidence_manifest);
            let evidence_manifest_digest = build_evidence_manifest_digest(&evidence_manifest)?;

            let (required_case_results, required_cases_passed) = if plan.required_cases.is_empty() {
                (None, None)
            } else {
                let evals = evaluate_required_cases(
                    &store.root,
                    &plan,
                    &runs,
                    &baseline_variant,
                    &candidate_variant,
                );
                let all_pass = evals.iter().all(|c| c.passed);
                (Some(evals), Some(all_pass))
            };

            let (ci_low, ci_high) = bootstrap_delta_ci(
                &baseline_scores,
                &candidate_scores,
                iterations,
                plan.settings.seed,
            );
            let baseline_rate = baseline_cov.complete_success_rate;
            let candidate_rate = candidate_cov.complete_success_rate;
            let delta = candidate_rate - baseline_rate;

            let same_variant = baseline_variant == candidate_variant;
            let judged_runs = if same_variant {
                baseline_cov.judged_runs
            } else {
                baseline_cov.judged_runs + candidate_cov.judged_runs
            };
            let judge_timeout_failures = if same_variant {
                baseline_cov.timed_out_runs
            } else {
                baseline_cov.timed_out_runs + candidate_cov.timed_out_runs
            };
            let unresolved_runs = if same_variant {
                baseline_cov.unresolved_runs
            } else {
                baseline_cov.unresolved_runs + candidate_cov.unresolved_runs
            };
            let coverage_complete = unresolved_runs == 0
                && baseline_cov.denominator_runs > 0
                && candidate_cov.denominator_runs > 0
                && baseline_cov.judged_runs == baseline_cov.denominator_runs
                && candidate_cov.judged_runs == candidate_cov.denominator_runs;

            let regression_flag = ci_high < 0.0 || required_cases_passed == Some(false);
            let computed_at = time::now_epoch_z();

            let fallback_id = format!(
                "A_{}_vs_{}_{}",
                candidate_variant,
                baseline_variant,
                &hash_json(&serde_json::json!({
                    "plan_id": plan.plan_id,
                    "baseline": baseline_variant,
                    "candidate": candidate_variant,
                    "at": computed_at,
                }))?[..10]
            );

            let portable_snapshot = if embed_portable_snapshot {
                Some(build_portable_snapshot(
                    &store.root,
                    &plan,
                    &runs,
                    &baseline_variant,
                    &candidate_variant,
                )?)
            } else {
                None
            };

            let scoped_runs: Vec<&EvalRun> = runs
                .iter()
                .filter(|r| {
                    r.plan_id == plan.plan_id
                        && (r.variant == baseline_variant || r.variant == candidate_variant)
                })
                .collect();
            let execution_mode_summary = build_execution_mode_summary(&plan, &scoped_runs);
            let advisory_grader_sensitivity = build_advisory_sensitivity_for_runs(&scoped_runs);
            let subject_binding = build_plan_subject_binding(&plan);

            let mut agg = EvalAggregate {
                schema_version: if plan_has_extended_contract_fields(&plan)
                    || execution_mode_summary.is_some()
                    || advisory_grader_sensitivity.is_some()
                {
                    "2.1.0".to_string()
                } else {
                    "2.0.0".to_string()
                },
                kind: "EVAL_AGGREGATE".to_string(),
                aggregate_id: aggregate_id.unwrap_or(fallback_id),
                plan_id: plan.plan_id,
                plan_hash: plan.plan_hash,
                baseline_variant,
                candidate_variant,
                baseline_n: baseline_cov.denominator_runs,
                candidate_n: candidate_cov.denominator_runs,
                baseline_judged_n: Some(baseline_cov.judged_runs),
                candidate_judged_n: Some(candidate_cov.judged_runs),
                baseline_coverage: Some(baseline_cov.clone()),
                candidate_coverage: Some(candidate_cov.clone()),
                unresolved_runs: Some(unresolved_runs),
                coverage_complete: Some(coverage_complete),
                baseline_success_rate: baseline_rate,
                candidate_success_rate: candidate_rate,
                delta_success_rate: delta,
                ci_low,
                ci_high,
                bootstrap_iterations: iterations,
                regression_flag,
                judged_runs,
                judge_timeout_failures,
                evidence_manifest: Some(evidence_manifest),
                evidence_manifest_digest: Some(evidence_manifest_digest),
                required_case_results,
                required_cases_passed,
                comparability_decision: normalized_comparability_decision,
                execution_mode_summary,
                advisory_grader_sensitivity,
                subject_binding,
                portable_snapshot,
                computed_at,
                aggregate_hash: String::new(),
            };
            agg.aggregate_hash = hash_json(&serde_json::to_value(&agg).unwrap())?;

            let path = write_json(eval_aggregate_path(store, &agg.aggregate_id), &agg)?;
            let missing_judged = baseline_cov.judged_runs == 0 || candidate_cov.judged_runs == 0;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.aggregate",
                    "status": if missing_judged { "partial_unjudged" } else { "ok" },
                    "path": path,
                    "aggregate_id": agg.aggregate_id,
                    "delta_success_rate": agg.delta_success_rate,
                    "ci": [agg.ci_low, agg.ci_high],
                    "baseline_n": agg.baseline_n,
                    "candidate_n": agg.candidate_n,
                    "baseline_judged_n": baseline_cov.judged_runs,
                    "candidate_judged_n": candidate_cov.judged_runs,
                    "judge_timeout_failures": agg.judge_timeout_failures,
                    "unresolved_runs": unresolved_runs,
                    "coverage_complete": coverage_complete,
                    "baseline_coverage": baseline_cov,
                    "candidate_coverage": candidate_cov,
                    "evidence_manifest_digest": agg.evidence_manifest_digest,
                    "required_cases_passed": agg.required_cases_passed,
                    "required_case_results": agg.required_case_results,
                    "execution_mode_summary": agg.execution_mode_summary,
                    "advisory_grader_sensitivity": agg.advisory_grader_sensitivity,
                    "subject_binding": agg.subject_binding,
                    "has_portable_snapshot": agg.portable_snapshot.is_some(),
                }))
                .unwrap()
            );

            if missing_judged {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_AGGREGATE_NO_JUDGED_RUNS: aggregate '{}' persisted partial evidence, but requires judged runs for both variants (baseline_judged={}, candidate_judged={}, judge_timeout_failures={}, unresolved_runs={})",
                    agg.aggregate_id,
                    baseline_cov.judged_runs,
                    candidate_cov.judged_runs,
                    agg.judge_timeout_failures,
                    unresolved_runs,
                )));
            }
        }
        EvalCommand::Gate {
            aggregate_id,
            min_runs,
            max_regression,
            mark_required,
        } => {
            let agg = load_aggregate(store, &aggregate_id)?;
            let (pass, reasons) =
                evaluate_gate_decision_with_store(&store.root, &agg, min_runs, max_regression)?;

            if mark_required {
                let required = EvalGateRequirement {
                    schema_version: "1.0.0".to_string(),
                    kind: "EVAL_GATE_REQUIREMENT".to_string(),
                    aggregate_id: aggregate_id.clone(),
                    min_runs,
                    max_regression,
                    decision_at_mark: pass,
                    marked_at: time::now_epoch_z(),
                };
                write_json(eval_gate_requirement_path(store), &required)?;
            }

            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.gate",
                    "status": if pass { "ok" } else { "failed" },
                    "aggregate_id": aggregate_id,
                    "pass": pass,
                    "reasons": reasons,
                    "min_runs": min_runs,
                    "max_regression": max_regression,
                    "marked_required": mark_required,
                    "judge_timeout_failures": agg.judge_timeout_failures,
                    "unresolved_runs": agg.unresolved_runs,
                    "coverage_complete": agg.coverage_complete,
                    "required_cases_passed": agg.required_cases_passed,
                    "required_case_results": agg.required_case_results,
                }))
                .unwrap()
            );

            if !pass {
                return Err(error::DecapodError::ValidationError(
                    "EVAL_GATE_FAILED: promotion gate rejected aggregate".to_string(),
                ));
            }
        }
        EvalCommand::BucketFailures {
            plan_id,
            variant,
            mode,
            model_id,
            prompt_hash,
            temperature,
        } => {
            let runs = load_all_runs_for_plan_from_store_root(&store.root, &plan_id)?;

            if matches!(mode, BucketMode::AgentAssisted)
                && (model_id.is_none() || prompt_hash.is_none())
            {
                return Err(error::DecapodError::ValidationError(
                    "agent-assisted bucketing requires --model-id and --prompt-hash".to_string(),
                ));
            }

            let mut reasons: Vec<(String, String)> = Vec::new();
            for run in runs.iter().filter(|r| r.variant == variant) {
                match resolve_run_judgment(&store.root, run) {
                    ResolvedJudgment::Judged { success: true, .. } => continue,
                    ResolvedJudgment::Judged {
                        success: false,
                        failure_reason,
                    } => {
                        let reason = failure_reason
                            .or_else(|| run.failure_reason.clone())
                            .unwrap_or_else(|| "unspecified_failure".to_string());
                        reasons.push((run.run_id.clone(), reason));
                    }
                    ResolvedJudgment::JudgeTimeout { failure_reason } => {
                        reasons.push((
                            run.run_id.clone(),
                            failure_reason.unwrap_or_else(|| "judge_timeout".to_string()),
                        ));
                    }
                    ResolvedJudgment::MalformedInput => {
                        reasons.push((run.run_id.clone(), "malformed_judge_input".to_string()));
                    }
                    ResolvedJudgment::UnavailableEvidence => {
                        reasons.push((
                            run.run_id.clone(),
                            "unavailable_verdict_evidence".to_string(),
                        ));
                    }
                    ResolvedJudgment::PendingJudgment => {
                        if run.status != "pass" {
                            let reason = run
                                .failure_reason
                                .clone()
                                .unwrap_or_else(|| "unspecified_failure".to_string());
                            reasons.push((run.run_id.clone(), reason));
                        }
                    }
                }
            }

            let mut grouped: HashMap<String, Vec<String>> = HashMap::new();
            for (run_id, reason) in reasons {
                let bucket = classify_failure(&reason);
                grouped.entry(bucket).or_default().push(run_id);
            }

            let mut buckets: Vec<FailureBucket> = grouped
                .into_iter()
                .map(|(bucket_id, mut run_ids)| {
                    run_ids.sort();
                    let count = run_ids.len() as u32;
                    let sample_run_ids = run_ids.into_iter().take(3).collect();
                    FailureBucket {
                        bucket_id,
                        count,
                        sample_run_ids,
                    }
                })
                .collect();
            buckets.sort_by(|a, b| a.bucket_id.cmp(&b.bucket_id));

            let mut artifact = FailureBucketArtifact {
                schema_version: "1.0.0".to_string(),
                kind: "FAILURE_BUCKETS".to_string(),
                plan_id: plan_id.clone(),
                variant: variant.clone(),
                mode: match mode {
                    BucketMode::Deterministic => "deterministic".to_string(),
                    BucketMode::AgentAssisted => "agent-assisted".to_string(),
                },
                model_id,
                prompt_hash,
                temperature,
                promotion_dependency_allowed: matches!(mode, BucketMode::Deterministic),
                total_failures: buckets.iter().map(|b| b.count).sum(),
                buckets,
                computed_at: time::now_epoch_z(),
                artifact_hash: String::new(),
            };
            artifact.artifact_hash = hash_json(&serde_json::to_value(&artifact).unwrap())?;

            let path = write_json(eval_bucket_path(store, &plan_id, &variant), &artifact)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.bucket-failures",
                    "status": "ok",
                    "path": path,
                    "total_failures": artifact.total_failures,
                    "promotion_dependency_allowed": artifact.promotion_dependency_allowed,
                }))
                .unwrap()
            );
        }
        EvalCommand::ProposeFixture { input_file } => {
            let raw = fs::read_to_string(&input_file).map_err(error::DecapodError::IoError)?;
            if raw.len() > MAX_SCENARIO_FIXTURE_BYTES {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_FIXTURE_SIZE_EXCEEDED: proposal input ({} bytes) exceeds limit ({MAX_SCENARIO_FIXTURE_BYTES} bytes)",
                    raw.len()
                )));
            }
            let input: RegressionScenarioFixtureInput =
                serde_json::from_str(&raw).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "EVAL_FIXTURE_MALFORMED: invalid scenario fixture input '{}': {e}",
                        input_file.display()
                    ))
                })?;
            // Proposal-only: strictly zero repository/store mutations; emits typed JSON on stdout.
            let proposal = propose_regression_scenario_fixture(input)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&proposal).map_err(|e| {
                    error::DecapodError::ValidationError(format!(
                        "failed to serialize fixture proposal: {e}"
                    ))
                })?
            );
        }
    }
    Ok(())
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "eval",
        "version": "0.2.0",
        "description": "Variance-aware evaluation artifacts, regression scenario fixture proposals, and promotion gates",
        "commands": [
            {"name": "plan", "parameters": ["task_set_id", "task_refs", "runs_per_variant", "settings", "required_cases", "execution_mode", "subject_repo", "baseline_revision", "candidate_revision", "policy_hash", "compiler_hash", "test_suite_hash"]},
            {"name": "ingest-run", "parameters": ["plan_id", "run_id", "variant", "task_ref", "status", "trace", "execution_mode", "external_state_mode", "subject_repo", "subject_revision", "subject_digest"]},
            {"name": "judge", "parameters": ["plan_id", "run_id", "json", "timeout_ms", "advisory_only", "judge_model_id", "judge_prompt_hash"]},
            {"name": "aggregate", "parameters": ["plan_id", "baseline_variant", "candidate_variant", "iterations"]},
            {"name": "gate", "parameters": ["aggregate_id", "min_runs", "max_regression", "mark_required"]},
            {"name": "bucket-failures", "parameters": ["plan_id", "variant", "mode"]},
            {"name": "propose-fixture", "parameters": ["input_file"]}
        ],
        "artifacts": ["EVAL_PLAN", "EVAL_RUN", "EVAL_VERDICT", "EVAL_AGGREGATE", "TRACE_BUNDLE", "FAILURE_BUCKETS", "REGRESSION_SCENARIO_FIXTURE_PROPOSAL", "REGRESSION_PROOF_VERDICT", "FAILURE_FAMILY_INDEX"],
        "storage": ["eval/plans", "eval/runs", "eval/verdicts", "eval/aggregates", "eval/traces", "eval/failure_buckets"]
    })
}

pub fn verify_eval_gate_for_publish(store_root: &Path) -> Result<(), error::DecapodError> {
    let failures = recheck_stored_eval_gate(store_root)?;
    if let Some(first) = failures.first() {
        return Err(error::DecapodError::ValidationError(format!(
            "Cannot publish: {}",
            if failures.len() == 1 {
                first.clone()
            } else {
                failures.join(" | ")
            }
        )));
    }
    Ok(())
}

pub fn validate_eval_gate_if_required(
    store_root: &Path,
) -> Result<Vec<String>, error::DecapodError> {
    recheck_stored_eval_gate(store_root)
}

fn recheck_stored_eval_gate(store_root: &Path) -> Result<Vec<String>, error::DecapodError> {
    let req_path = eval_gate_requirement_path_from_store_root(store_root);
    if !req_path.exists() {
        return Ok(vec![]);
    }

    let raw = fs::read_to_string(&req_path).map_err(error::DecapodError::IoError)?;
    let req: EvalGateRequirement = serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "Invalid eval gate requirement artifact {}: {}",
            req_path.display(),
            e
        ))
    })?;

    let agg_path = eval_aggregate_path_from_store_root(store_root, &req.aggregate_id);
    if !agg_path.exists() {
        return Ok(vec![format!(
            "required eval aggregate '{}' missing at {}",
            req.aggregate_id,
            agg_path.display()
        )]);
    }
    let agg = load_aggregate_from_store_root(store_root, &req.aggregate_id)?;
    let (pass, reasons) =
        evaluate_gate_decision_with_store(store_root, &agg, req.min_runs, req.max_regression)?;
    if pass {
        Ok(vec![])
    } else {
        Ok(vec![format!(
            "eval gate failed for aggregate '{}': {}",
            req.aggregate_id,
            reasons.join(" | ")
        )])
    }
}

fn verify_aggregate_hash(aggregate: &EvalAggregate) -> Result<bool, error::DecapodError> {
    if aggregate.aggregate_hash.is_empty() {
        return Ok(false);
    }
    let mut copy = aggregate.clone();
    copy.aggregate_hash = String::new();
    let expected = hash_json(&serde_json::to_value(&copy).unwrap())?;
    Ok(expected == aggregate.aggregate_hash)
}

fn verify_verdict_hash(verdict: &EvalVerdict) -> bool {
    if verdict.verdict_hash.is_empty() {
        return false;
    }
    let mut copy = verdict.clone();
    copy.verdict_hash = String::new();
    serde_json::to_value(&copy)
        .ok()
        .and_then(|val| hash_json(&val).ok())
        .is_some_and(|expected| expected == verdict.verdict_hash)
}

fn verify_run_hash(run: &EvalRun) -> bool {
    if run.run_hash.is_empty() {
        return false;
    }
    let mut copy = run.clone();
    copy.run_hash = String::new();
    serde_json::to_value(&copy)
        .ok()
        .and_then(|val| hash_json(&val).ok())
        .is_some_and(|expected| expected == run.run_hash)
}

fn verify_trace_bundle_hash(trace: &TraceBundle) -> bool {
    if trace.trace_hash.is_empty() {
        return false;
    }
    let mut copy = trace.clone();
    copy.trace_hash = String::new();
    serde_json::to_value(&copy)
        .ok()
        .and_then(|val| hash_json(&val).ok())
        .is_some_and(|expected| expected == trace.trace_hash)
}

fn verify_trace_for_run(run: &EvalRun) -> bool {
    match (&run.trace_bundle_ref, &run.trace_hash) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(ref_path), expected_hash) => {
            let Ok(trace) = load_json::<TraceBundle>(PathBuf::from(ref_path), "TRACE_BUNDLE")
            else {
                return false;
            };
            if !verify_trace_bundle_hash(&trace) || trace.run_id != run.run_id {
                return false;
            }
            if let Some(exp) = expected_hash
                && exp != &trace.trace_hash
            {
                return false;
            }
            true
        }
    }
}

fn effective_slot(run: &EvalRun) -> u32 {
    run.slot_index.unwrap_or(run.attempt_index)
}

fn run_has_extended_contract_fields(run: &EvalRun) -> bool {
    run.execution_mode.is_some()
        || run.external_state_mode.is_some()
        || run.subject_repo.is_some()
        || run.subject_revision.is_some()
        || run.subject_digest.is_some()
        || run.policy_hash.is_some()
        || run.compiler_hash.is_some()
        || run.test_suite_hash.is_some()
        || run.holdout_frozen_digest.is_some()
}

fn plan_has_extended_contract_fields(plan: &EvalPlan) -> bool {
    plan.execution_mode.is_some()
        || plan.subject_repo.is_some()
        || plan.baseline_revision.is_some()
        || plan.candidate_revision.is_some()
        || plan.baseline_subject_digest.is_some()
        || plan.candidate_subject_digest.is_some()
        || plan.policy_hash.is_some()
        || plan.compiler_hash.is_some()
        || plan.test_suite_hash.is_some()
        || !plan.replay_fidelity_limits.is_empty()
}

fn compute_observation_digest(run: &EvalRun) -> Result<String, error::DecapodError> {
    if !run_has_extended_contract_fields(run) {
        return hash_json(&serde_json::json!({
            "plan_id": run.plan_id,
            "run_id": run.run_id,
            "variant": run.variant,
            "task_ref": run.task_ref,
            "attempt_index": run.attempt_index,
            "slot_index": run.slot_index,
            "supersedes_run_id": run.supersedes_run_id,
            "status": run.status,
            "failure_reason": run.failure_reason,
            "duration_ms": run.duration_ms,
            "cost_usd": run.cost_usd,
            "trace_hash": run.trace_hash,
            "deterministic_criterion_passed": run.deterministic_criterion_passed,
            "fixture_version": run.fixture_version,
            "criterion_version": run.criterion_version,
            "input_digest": run.input_digest,
        }));
    }
    hash_json(&serde_json::json!({
        "plan_id": run.plan_id,
        "run_id": run.run_id,
        "variant": run.variant,
        "task_ref": run.task_ref,
        "attempt_index": run.attempt_index,
        "slot_index": run.slot_index,
        "supersedes_run_id": run.supersedes_run_id,
        "status": run.status,
        "failure_reason": run.failure_reason,
        "duration_ms": run.duration_ms,
        "cost_usd": run.cost_usd,
        "trace_hash": run.trace_hash,
        "deterministic_criterion_passed": run.deterministic_criterion_passed,
        "fixture_version": run.fixture_version,
        "criterion_version": run.criterion_version,
        "input_digest": run.input_digest,
        "execution_mode": run.execution_mode,
        "external_state_mode": run.external_state_mode,
        "subject_repo": run.subject_repo,
        "subject_revision": run.subject_revision,
        "subject_digest": run.subject_digest,
        "policy_hash": run.policy_hash,
        "compiler_hash": run.compiler_hash,
        "test_suite_hash": run.test_suite_hash,
        "holdout_frozen_digest": run.holdout_frozen_digest,
    }))
}

fn effective_observation_digest(run: &EvalRun) -> Result<String, error::DecapodError> {
    compute_observation_digest(run)
}

fn compute_judge_input_digest(
    observation_digest: &str,
    payload_text: &str,
) -> Result<String, error::DecapodError> {
    let payload_digest = hash_bytes(payload_text.as_bytes());
    hash_json(&serde_json::json!({
        "observation_digest": observation_digest,
        "payload_digest": payload_digest,
    }))
}

fn recompute_plan_hash(plan: &EvalPlan) -> Result<String, error::DecapodError> {
    if !plan_has_extended_contract_fields(plan) {
        if plan.required_cases.is_empty() && plan.policy_version.is_none() {
            return hash_json(&serde_json::json!({
                "task_set_id": plan.task_set_id,
                "task_refs": plan.task_refs,
                "runs_per_variant": plan.runs_per_variant,
                "settings": plan.settings,
            }));
        }
        return hash_json(&serde_json::json!({
            "task_set_id": plan.task_set_id,
            "task_refs": plan.task_refs,
            "runs_per_variant": plan.runs_per_variant,
            "settings": plan.settings,
            "required_cases": plan.required_cases,
            "policy_version": plan.policy_version,
        }));
    }
    hash_json(&serde_json::json!({
        "task_set_id": plan.task_set_id,
        "task_refs": plan.task_refs,
        "runs_per_variant": plan.runs_per_variant,
        "settings": plan.settings,
        "required_cases": plan.required_cases,
        "policy_version": plan.policy_version,
        "execution_mode": plan.execution_mode,
        "subject_repo": plan.subject_repo,
        "baseline_revision": plan.baseline_revision,
        "candidate_revision": plan.candidate_revision,
        "baseline_subject_digest": plan.baseline_subject_digest,
        "candidate_subject_digest": plan.candidate_subject_digest,
        "policy_hash": plan.policy_hash,
        "compiler_hash": plan.compiler_hash,
        "test_suite_hash": plan.test_suite_hash,
        "replay_fidelity_limits": plan.replay_fidelity_limits,
    }))
}

fn parse_required_case_spec(raw: &str) -> Result<RequiredEvalCase, error::DecapodError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "invalid --required-case: specification cannot be empty".to_string(),
        ));
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str::<RequiredEvalCase>(trimmed).map_err(|e| {
            error::DecapodError::ValidationError(format!(
                "invalid --required-case JSON '{trimmed}': {e}"
            ))
        });
    }
    let mut case_id = String::new();
    let mut fixture_version = String::new();
    let mut criterion_version = String::new();
    let mut input_digest = String::new();
    let mut planned_slots: u32 = 1;
    let mut independent_criterion = false;
    let mut partition: Option<EvalCasePartition> = None;
    let mut holdout_frozen_digest: Option<String> = None;
    let mut policy_hash: Option<String> = None;
    let mut compiler_hash: Option<String> = None;
    let mut test_suite_hash: Option<String> = None;
    let mut require_failing_baseline: Option<bool> = None;
    for part in trimmed.split(',') {
        let piece = part.trim();
        if piece.is_empty() {
            continue;
        }
        let mut kv = piece.splitn(2, '=');
        let key = kv.next().unwrap_or_default().trim();
        let val = kv.next().unwrap_or_default().trim();
        if val.is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "invalid --required-case token '{piece}': expected key=value"
            )));
        }
        match key {
            "case_id" | "task_ref" | "id" => case_id = val.to_string(),
            "fixture_version" => fixture_version = val.to_string(),
            "criterion_version" => criterion_version = val.to_string(),
            "input_digest" => input_digest = val.to_string(),
            "planned_slots" => {
                planned_slots = val.parse::<u32>().map_err(|_| {
                    error::DecapodError::ValidationError(format!(
                        "invalid planned_slots '{val}' in --required-case '{trimmed}'"
                    ))
                })?;
            }
            "independent_criterion" => {
                independent_criterion = match val {
                    "true" | "1" => true,
                    "false" | "0" => false,
                    _ => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "invalid independent_criterion '{val}' in --required-case '{trimmed}': expected true|false"
                        )));
                    }
                };
            }
            "partition" => {
                partition = Some(match val.to_ascii_lowercase().as_str() {
                    "regression" => EvalCasePartition::Regression,
                    "adversarial" => EvalCasePartition::Adversarial,
                    "holdout" => EvalCasePartition::Holdout,
                    other => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "invalid partition '{other}' in --required-case '{trimmed}': expected regression|adversarial|holdout"
                        )));
                    }
                });
            }
            "holdout_frozen_digest" => holdout_frozen_digest = Some(val.to_string()),
            "policy_hash" => policy_hash = Some(val.to_string()),
            "compiler_hash" => compiler_hash = Some(val.to_string()),
            "test_suite_hash" => test_suite_hash = Some(val.to_string()),
            "require_failing_baseline" => {
                require_failing_baseline = Some(match val {
                    "true" | "1" => true,
                    "false" | "0" => false,
                    _ => {
                        return Err(error::DecapodError::ValidationError(format!(
                            "invalid require_failing_baseline '{val}' in --required-case '{trimmed}': expected true|false"
                        )));
                    }
                });
            }
            other => {
                return Err(error::DecapodError::ValidationError(format!(
                    "unknown field '{other}' in --required-case '{trimmed}'"
                )));
            }
        }
    }
    Ok(RequiredEvalCase {
        case_id,
        fixture_version,
        criterion_version,
        input_digest,
        planned_slots,
        independent_criterion,
        partition,
        holdout_frozen_digest,
        policy_hash,
        compiler_hash,
        test_suite_hash,
        require_failing_baseline,
    })
}

fn validate_and_normalize_required_cases(
    cases: &mut [RequiredEvalCase],
    runs_per_variant: u32,
) -> Result<(), error::DecapodError> {
    if cases.is_empty() {
        return Ok(());
    }
    let mut seen = BTreeSet::new();
    let mut total_slots: u32 = 0;
    for c in cases.iter_mut() {
        c.case_id = c.case_id.trim().to_string();
        c.fixture_version = c.fixture_version.trim().to_string();
        c.criterion_version = c.criterion_version.trim().to_string();
        c.input_digest = c.input_digest.trim().to_string();
        c.holdout_frozen_digest = trim_non_empty(c.holdout_frozen_digest.take());
        c.policy_hash = trim_non_empty(c.policy_hash.take());
        c.compiler_hash = trim_non_empty(c.compiler_hash.take());
        c.test_suite_hash = trim_non_empty(c.test_suite_hash.take());
        if c.case_id.is_empty()
            || c.fixture_version.is_empty()
            || c.criterion_version.is_empty()
            || c.input_digest.is_empty()
        {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_REQUIRED_CASE_INVALID: case_id, fixture_version, criterion_version, and input_digest must all be non-empty (got case_id='{}')",
                c.case_id
            )));
        }
        if c.partition == Some(EvalCasePartition::Holdout) {
            if c.holdout_frozen_digest.is_none() {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_HOLDOUT_NOT_FROZEN: holdout case '{}' requires a non-empty holdout_frozen_digest independent of repair",
                    c.case_id
                )));
            }
            if !c.independent_criterion {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_HOLDOUT_REQUIRES_INDEPENDENT_CRITERION: holdout case '{}' requires independent_criterion=true",
                    c.case_id
                )));
            }
        }
        if c.planned_slots == 0 {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_REQUIRED_CASE_INVALID: required case '{}' planned_slots must be >= 1",
                c.case_id
            )));
        }
        if !seen.insert(c.case_id.clone()) {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_REQUIRED_CASE_DUPLICATE: required case '{}' declared more than once",
                c.case_id
            )));
        }
        total_slots = total_slots.saturating_add(c.planned_slots);
    }
    if total_slots > runs_per_variant {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_REQUIRED_CASE_BUDGET_MISMATCH: sum of required_cases planned_slots ({total_slots}) exceeds runs_per_variant ({runs_per_variant})"
        )));
    }
    cases.sort_by(|a, b| a.case_id.cmp(&b.case_id));
    Ok(())
}

fn sort_evidence_manifest(manifest: &mut [EvalRunEvidenceRecord]) {
    manifest.sort_by(|a, b| {
        a.variant
            .cmp(&b.variant)
            .then_with(|| a.task_ref.cmp(&b.task_ref))
            .then_with(|| a.slot_index.cmp(&b.slot_index))
            .then_with(|| a.attempt_index.cmp(&b.attempt_index))
            .then_with(|| a.run_id.cmp(&b.run_id))
    });
}

fn build_evidence_manifest_digest(
    manifest: &[EvalRunEvidenceRecord],
) -> Result<String, error::DecapodError> {
    hash_json(&serde_json::to_value(manifest).unwrap())
}

fn diff_evidence_manifest_subjects(
    stored: &[EvalRunEvidenceRecord],
    live: &[EvalRunEvidenceRecord],
) -> Vec<String> {
    let stored_map: BTreeMap<(&str, &str), &EvalRunEvidenceRecord> = stored
        .iter()
        .map(|r| ((r.variant.as_str(), r.run_id.as_str()), r))
        .collect();
    let live_map: BTreeMap<(&str, &str), &EvalRunEvidenceRecord> = live
        .iter()
        .map(|r| ((r.variant.as_str(), r.run_id.as_str()), r))
        .collect();
    let mut subjects = BTreeSet::new();
    for (key, s_rec) in &stored_map {
        match live_map.get(key) {
            None => {
                subjects.insert(format!("{}:{}(missing)", s_rec.run_id, s_rec.task_ref));
            }
            Some(l_rec) if *l_rec != *s_rec => {
                subjects.insert(format!("{}:{}(changed)", l_rec.run_id, l_rec.task_ref));
            }
            Some(_) => {}
        }
    }
    for (key, l_rec) in &live_map {
        if !stored_map.contains_key(key) {
            subjects.insert(format!("{}:{}(added)", l_rec.run_id, l_rec.task_ref));
        }
    }
    subjects.into_iter().take(8).collect()
}

fn build_portable_snapshot(
    store_root: &Path,
    plan: &EvalPlan,
    runs: &[EvalRun],
    baseline_variant: &str,
    candidate_variant: &str,
) -> Result<PortableEvalSnapshot, error::DecapodError> {
    let mut scoped_runs: Vec<EvalRun> = runs
        .iter()
        .filter(|r| {
            r.plan_id == plan.plan_id
                && (r.variant == baseline_variant || r.variant == candidate_variant)
        })
        .cloned()
        .collect();
    scoped_runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));

    let mut verdicts = BTreeMap::new();
    let mut traces = BTreeMap::new();
    for run in &scoped_runs {
        let (_, verdict_opt) = resolve_run_judgment_detailed(store_root, run);
        if let Some(v) = verdict_opt {
            verdicts.insert(run.run_id.clone(), v);
        }
        if let Some(ref trace_path) = run.trace_bundle_ref
            && let Ok(trace) = load_json::<TraceBundle>(PathBuf::from(trace_path), "TRACE_BUNDLE")
        {
            traces.insert(run.run_id.clone(), trace);
        }
    }

    let snapshot_digest = hash_json(&serde_json::json!({
        "schema_version": "1.0.0",
        "plan": plan,
        "runs": scoped_runs,
        "verdicts": verdicts,
        "traces": traces,
    }))?;
    Ok(PortableEvalSnapshot {
        schema_version: "1.0.0".to_string(),
        plan: plan.clone(),
        runs: scoped_runs,
        verdicts,
        traces,
        snapshot_digest,
    })
}

fn resolve_run_judgment_from_snapshot(
    snapshot: &PortableEvalSnapshot,
    run: &EvalRun,
) -> (ResolvedJudgment, Option<EvalVerdict>) {
    if !verify_run_hash(run) {
        return (ResolvedJudgment::UnavailableEvidence, None);
    }
    if run.trace_bundle_ref.is_some() || run.trace_hash.is_some() {
        let Some(trace) = snapshot.traces.get(&run.run_id) else {
            return (ResolvedJudgment::UnavailableEvidence, None);
        };
        if !verify_trace_bundle_hash(trace) || trace.run_id != run.run_id {
            return (ResolvedJudgment::UnavailableEvidence, None);
        }
        if let Some(ref exp) = run.trace_hash
            && exp != &trace.trace_hash
        {
            return (ResolvedJudgment::UnavailableEvidence, None);
        }
    }
    if run.verdict_ref.is_none() && run.latest_judge_outcome == Some(JudgeOutcome::PendingJudgment)
    {
        return (ResolvedJudgment::PendingJudgment, None);
    }
    let Some(verdict) = snapshot.verdicts.get(&run.run_id) else {
        return match run.latest_judge_outcome {
            Some(JudgeOutcome::JudgeTimeout) => (
                ResolvedJudgment::JudgeTimeout {
                    failure_reason: Some("judge_timeout".to_string()),
                },
                None,
            ),
            Some(JudgeOutcome::MalformedInput) => (ResolvedJudgment::MalformedInput, None),
            Some(JudgeOutcome::UnavailableEvidence) | Some(JudgeOutcome::Judged) => {
                (ResolvedJudgment::UnavailableEvidence, None)
            }
            Some(JudgeOutcome::PendingJudgment) | None => (ResolvedJudgment::PendingJudgment, None),
        };
    };
    if !verdict_matches_run(verdict, run) {
        return (ResolvedJudgment::UnavailableEvidence, None);
    }
    (resolved_from_verdict(verdict), Some(verdict.clone()))
}

fn verify_portable_snapshot(
    aggregate: &EvalAggregate,
    snapshot: &PortableEvalSnapshot,
) -> Result<Vec<String>, error::DecapodError> {
    let mut errors = Vec::new();
    let recomputed_snapshot_digest = hash_json(&serde_json::json!({
        "schema_version": snapshot.schema_version,
        "plan": snapshot.plan,
        "runs": snapshot.runs,
        "verdicts": snapshot.verdicts,
        "traces": snapshot.traces,
    }))?;
    if recomputed_snapshot_digest != snapshot.snapshot_digest {
        errors.push(format!(
            "EVAL_EVIDENCE_UNAVAILABLE: portable snapshot for plan '{}' failed digest integrity check",
            aggregate.plan_id
        ));
        return Ok(errors);
    }
    if snapshot.plan.plan_id != aggregate.plan_id
        || snapshot.plan.plan_hash != aggregate.plan_hash
        || recompute_plan_hash(&snapshot.plan)? != snapshot.plan.plan_hash
    {
        errors.push(format!(
            "EVAL_EVIDENCE_UNAVAILABLE: portable snapshot plan '{}' does not match aggregate plan_hash '{}'",
            aggregate.plan_id, aggregate.plan_hash
        ));
        return Ok(errors);
    }
    let (Some(stored_base), Some(stored_cand)) =
        (&aggregate.baseline_coverage, &aggregate.candidate_coverage)
    else {
        errors.push(format!(
            "EVAL_EVIDENCE_UNAVAILABLE: aggregate '{}' lacks coverage summaries required for portable snapshot verification",
            aggregate.aggregate_id
        ));
        return Ok(errors);
    };

    let (snap_base, _, snap_base_manifest) = evaluate_variant_coverage_with_resolver(
        &snapshot.plan,
        &snapshot.runs,
        &aggregate.baseline_variant,
        |run| resolve_run_judgment_from_snapshot(snapshot, run),
    );
    let (snap_cand, _, snap_cand_manifest) = evaluate_variant_coverage_with_resolver(
        &snapshot.plan,
        &snapshot.runs,
        &aggregate.candidate_variant,
        |run| resolve_run_judgment_from_snapshot(snapshot, run),
    );
    if &snap_base != stored_base || &snap_cand != stored_cand {
        errors.push(format!(
            "EVAL_AGGREGATE_STALE_EVIDENCE: portable snapshot coverage for plan '{}' diverged from aggregate '{}'",
            aggregate.plan_id, aggregate.aggregate_id
        ));
    }
    let mut snap_manifest = snap_base_manifest;
    if aggregate.baseline_variant != aggregate.candidate_variant {
        snap_manifest.extend(snap_cand_manifest);
    }
    sort_evidence_manifest(&mut snap_manifest);
    let snap_manifest_digest = build_evidence_manifest_digest(&snap_manifest)?;
    if aggregate.evidence_manifest_digest.as_deref() != Some(snap_manifest_digest.as_str()) {
        errors.push(format!(
            "EVAL_AGGREGATE_STALE_EVIDENCE: portable snapshot per-run manifest for plan '{}' diverged from aggregate '{}'",
            aggregate.plan_id, aggregate.aggregate_id
        ));
    }
    if !snapshot.plan.required_cases.is_empty() {
        let snap_req = evaluate_required_cases_with_resolver(
            &snapshot.plan,
            &snapshot.runs,
            &aggregate.baseline_variant,
            &aggregate.candidate_variant,
            |run| resolve_run_judgment_from_snapshot(snapshot, run),
        );
        if aggregate.required_case_results.as_ref() != Some(&snap_req) {
            errors.push(format!(
                "EVAL_AGGREGATE_STALE_EVIDENCE: portable snapshot required-case evaluation for plan '{}' diverged from aggregate '{}'",
                aggregate.plan_id, aggregate.aggregate_id
            ));
        }
        for c in &snap_req {
            if !c.passed
                && let Some(ref r) = c.reason
            {
                errors.push(r.clone());
            }
        }
    }
    Ok(errors)
}

fn evaluate_gate_decision_with_store(
    store_root: &Path,
    aggregate: &EvalAggregate,
    min_runs: u32,
    max_regression: f64,
) -> Result<(bool, Vec<String>), error::DecapodError> {
    let mut reasons = Vec::new();
    if !verify_aggregate_hash(aggregate)? {
        reasons.push(format!(
            "EVAL_AGGREGATE_HASH_MISMATCH: aggregate '{}' failed digest verification; recompute with 'decapod qa eval aggregate'",
            aggregate.aggregate_id
        ));
    }

    let (_, mut base_reasons) = evaluate_gate_decision(aggregate, min_runs, max_regression);
    reasons.append(&mut base_reasons);

    // Fail-closed live recheck against store evidence (#2495):
    // missing plan or run/verdict/trace evidence NEVER skips live recheck.
    // A self-contained portable snapshot is accepted ONLY if its cryptographic
    // contents independently prove equivalent plan, coverage, and per-run manifest scope.
    let plan_path = eval_plan_path_from_store_root(store_root, &aggregate.plan_id);
    if !plan_path.exists() {
        if let Some(ref snapshot) = aggregate.portable_snapshot {
            let mut snap_errors = verify_portable_snapshot(aggregate, snapshot)?;
            reasons.append(&mut snap_errors);
        } else {
            reasons.push(format!(
                "EVAL_EVIDENCE_UNAVAILABLE: required plan '{}' is unavailable at {}; restore plan evidence or embed a verified portable snapshot and recompute aggregate '{}'",
                aggregate.plan_id,
                plan_path.display(),
                aggregate.aggregate_id,
            ));
        }
        return Ok((reasons.is_empty(), reasons));
    }

    if let (Some(stored_base), Some(stored_cand)) =
        (&aggregate.baseline_coverage, &aggregate.candidate_coverage)
    {
        match load_plan_from_store_root(store_root, &aggregate.plan_id) {
            Ok(plan) => {
                let live_plan_hash = recompute_plan_hash(&plan)?;
                if live_plan_hash != plan.plan_hash {
                    reasons.push(format!(
                        "EVAL_EVIDENCE_UNAVAILABLE: stored plan '{}' failed integrity verification (recomputed {} != declared {})",
                        plan.plan_id, live_plan_hash, plan.plan_hash
                    ));
                } else if plan.plan_hash != aggregate.plan_hash {
                    reasons.push(format!(
                        "EVAL_AGGREGATE_STALE_PLAN: aggregate '{}' plan_hash ({}) differs from stored plan '{}' ({}); recompute aggregate",
                        aggregate.aggregate_id, aggregate.plan_hash, plan.plan_id, plan.plan_hash
                    ));
                } else {
                    match load_all_runs_for_plan_from_store_root(store_root, &aggregate.plan_id) {
                        Ok(runs) => {
                            let (live_base, _, live_base_manifest) =
                                evaluate_variant_coverage_with_manifest(
                                    store_root,
                                    &plan,
                                    &runs,
                                    &aggregate.baseline_variant,
                                );
                            let (live_cand, _, live_cand_manifest) =
                                evaluate_variant_coverage_with_manifest(
                                    store_root,
                                    &plan,
                                    &runs,
                                    &aggregate.candidate_variant,
                                );

                            let mut live_manifest = live_base_manifest;
                            if aggregate.baseline_variant != aggregate.candidate_variant {
                                live_manifest.extend(live_cand_manifest);
                            }
                            sort_evidence_manifest(&mut live_manifest);
                            let live_manifest_digest =
                                build_evidence_manifest_digest(&live_manifest)?;

                            for rec in &live_manifest {
                                if rec.outcome == JudgeOutcome::UnavailableEvidence {
                                    reasons.push(format!(
                                        "EVAL_EVIDENCE_UNAVAILABLE: live evidence unavailable or tampered for run '{}' (variant={}, task_ref={})",
                                        rec.run_id, rec.variant, rec.task_ref
                                    ));
                                }
                            }

                            let coverage_diverged =
                                &live_base != stored_base || &live_cand != stored_cand;
                            let manifest_diverged = aggregate.evidence_manifest_digest.as_deref()
                                != Some(live_manifest_digest.as_str());

                            if coverage_diverged || manifest_diverged {
                                let subjects = aggregate
                                    .evidence_manifest
                                    .as_deref()
                                    .map(|stored| {
                                        diff_evidence_manifest_subjects(stored, &live_manifest)
                                    })
                                    .unwrap_or_default();
                                let subject_note = if subjects.is_empty() {
                                    String::new()
                                } else {
                                    format!(" (diverged: {})", subjects.join(", "))
                                };
                                reasons.push(format!(
                                    "EVAL_AGGREGATE_STALE_EVIDENCE: underlying runs/verdicts for plan '{}' diverged from aggregate '{}'{} ; recompute with 'decapod qa eval aggregate'",
                                    aggregate.plan_id, aggregate.aggregate_id, subject_note
                                ));
                            }

                            if !plan.required_cases.is_empty() {
                                let live_req = evaluate_required_cases(
                                    store_root,
                                    &plan,
                                    &runs,
                                    &aggregate.baseline_variant,
                                    &aggregate.candidate_variant,
                                );
                                if aggregate.required_case_results.as_ref() != Some(&live_req) {
                                    reasons.push(format!(
                                        "EVAL_AGGREGATE_STALE_EVIDENCE: live required-case evidence for plan '{}' diverged from aggregate '{}'; recompute with 'decapod qa eval aggregate'",
                                        aggregate.plan_id, aggregate.aggregate_id
                                    ));
                                }
                                for eval_case in &live_req {
                                    if !eval_case.passed
                                        && let Some(ref reason) = eval_case.reason
                                        && !reasons.iter().any(|r| r == reason)
                                    {
                                        reasons.push(reason.clone());
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            reasons.push(format!(
                                "EVAL_EVIDENCE_UNAVAILABLE: failed to load runs for plan '{}': {}",
                                aggregate.plan_id, err
                            ));
                        }
                    }
                }
            }
            Err(err) => {
                reasons.push(format!(
                    "EVAL_EVIDENCE_UNAVAILABLE: failed to load plan '{}': {}",
                    aggregate.plan_id, err
                ));
            }
        }
    }

    Ok((reasons.is_empty(), reasons))
}

fn evaluate_gate_decision(
    aggregate: &EvalAggregate,
    min_runs: u32,
    max_regression: f64,
) -> (bool, Vec<String>) {
    let mut reasons = Vec::new();
    let (Some(base_cov), Some(cand_cov), Some(coverage_complete)) = (
        &aggregate.baseline_coverage,
        &aggregate.candidate_coverage,
        aggregate.coverage_complete,
    ) else {
        reasons.push(format!(
            "EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE: aggregate '{}' (schema {}) lacks per-variant denominator and timeout coverage; recompute with 'decapod qa eval aggregate'",
            aggregate.aggregate_id, aggregate.schema_version
        ));
        return (false, reasons);
    };

    if base_cov.judged_runs < min_runs {
        reasons.push(format!(
            "baseline judged_runs {} is below minimum {}",
            base_cov.judged_runs, min_runs
        ));
    }
    if cand_cov.judged_runs < min_runs {
        reasons.push(format!(
            "candidate judged_runs {} is below minimum {}",
            cand_cov.judged_runs, min_runs
        ));
    }
    if aggregate.bootstrap_iterations == 0 {
        reasons.push("bootstrap_iterations must be > 0".to_string());
    }
    let effective_timeouts = aggregate
        .judge_timeout_failures
        .max(base_cov.timed_out_runs)
        .max(cand_cov.timed_out_runs);
    if effective_timeouts > 0 {
        reasons.push(format!(
            "judge_timeout_failures must be 0 (got {}, baseline_timed_out={}, candidate_timed_out={})",
            aggregate.judge_timeout_failures, base_cov.timed_out_runs, cand_cov.timed_out_runs
        ));
    }
    let unresolved = aggregate
        .unresolved_runs
        .unwrap_or_else(|| base_cov.unresolved_runs + cand_cov.unresolved_runs);
    if !coverage_complete
        || unresolved > 0
        || base_cov.unresolved_runs > 0
        || cand_cov.unresolved_runs > 0
    {
        reasons.push(format!(
            "EVAL_INCOMPLETE_COVERAGE: unresolved evaluation attempts remain (unresolved={}, baseline[expected={}, observed={}, judged={}, timed_out={}, pending={}, malformed={}, unavailable={}, missing={}], candidate[expected={}, observed={}, judged={}, timed_out={}, pending={}, malformed={}, unavailable={}, missing={}])",
            unresolved,
            base_cov.expected_runs,
            base_cov.observed_runs,
            base_cov.judged_runs,
            base_cov.timed_out_runs,
            base_cov.pending_runs,
            base_cov.malformed_input_runs,
            base_cov.unavailable_evidence_runs,
            base_cov.missing_runs,
            cand_cov.expected_runs,
            cand_cov.observed_runs,
            cand_cov.judged_runs,
            cand_cov.timed_out_runs,
            cand_cov.pending_runs,
            cand_cov.malformed_input_runs,
            cand_cov.unavailable_evidence_runs,
            cand_cov.missing_runs,
        ));
    }
    if let Some(ref req_cases) = aggregate.required_case_results {
        for eval_case in req_cases {
            if !eval_case.passed {
                reasons.push(eval_case.reason.clone().unwrap_or_else(|| {
                    format!(
                        "EVAL_REQUIRED_CASE_FAILED: required case '{}' did not pass (decision={})",
                        eval_case.case_id, eval_case.decision
                    )
                }));
            }
        }
    } else if aggregate.required_cases_passed == Some(false) {
        reasons.push(
            "EVAL_REQUIRED_CASE_FAILED: one or more protected required cases failed".to_string(),
        );
    }
    if aggregate.ci_high < -max_regression {
        reasons.push(format!(
            "regression detected: CI upper {:.4} < -max_regression {:.4}",
            aggregate.ci_high, max_regression
        ));
    }
    (reasons.is_empty(), reasons)
}

#[derive(Debug, Clone)]
enum ResolvedJudgment {
    Judged {
        success: bool,
        failure_reason: Option<String>,
    },
    JudgeTimeout {
        failure_reason: Option<String>,
    },
    MalformedInput,
    PendingJudgment,
    UnavailableEvidence,
}

fn resolved_from_verdict(verdict: &EvalVerdict) -> ResolvedJudgment {
    if verdict.timed_out || verdict.outcome == JudgeOutcome::JudgeTimeout {
        return ResolvedJudgment::JudgeTimeout {
            failure_reason: verdict.failure_reason.clone(),
        };
    }
    match verdict.outcome {
        JudgeOutcome::Judged => ResolvedJudgment::Judged {
            success: verdict.success,
            failure_reason: verdict.failure_reason.clone(),
        },
        JudgeOutcome::JudgeTimeout => ResolvedJudgment::JudgeTimeout {
            failure_reason: verdict.failure_reason.clone(),
        },
        JudgeOutcome::MalformedInput => ResolvedJudgment::MalformedInput,
        JudgeOutcome::PendingJudgment => ResolvedJudgment::PendingJudgment,
        JudgeOutcome::UnavailableEvidence => ResolvedJudgment::UnavailableEvidence,
    }
}

fn verdict_matches_run(verdict: &EvalVerdict, run: &EvalRun) -> bool {
    if verdict.plan_id != run.plan_id || verdict.run_id != run.run_id {
        return false;
    }
    if let Some(v_variant) = verdict.variant.as_deref()
        && v_variant != run.variant
    {
        return false;
    }
    if let Some(v_task) = verdict.task_ref.as_deref()
        && v_task != run.task_ref
    {
        return false;
    }
    if let Some(v_attempt) = verdict.attempt_index
        && v_attempt != run.attempt_index
    {
        return false;
    }
    let Ok(current_obs) = effective_observation_digest(run) else {
        return false;
    };
    if !run.observation_digest.is_empty() && run.observation_digest != current_obs {
        return false;
    }
    if (!run.observation_digest.is_empty() || verdict.observation_digest.is_some())
        && verdict.observation_digest.as_deref() != Some(current_obs.as_str())
    {
        return false;
    }
    if verdict.trace_hash != run.trace_hash {
        return false;
    }
    verify_verdict_hash(verdict)
}

fn resolve_run_judgment_detailed(
    store_root: &Path,
    run: &EvalRun,
) -> (ResolvedJudgment, Option<EvalVerdict>) {
    if !verify_run_hash(run) {
        return (ResolvedJudgment::UnavailableEvidence, None);
    }
    if !verify_trace_for_run(run) {
        return (ResolvedJudgment::UnavailableEvidence, None);
    }
    if run.verdict_ref.is_none() && run.latest_judge_outcome == Some(JudgeOutcome::PendingJudgment)
    {
        return (ResolvedJudgment::PendingJudgment, None);
    }
    let candidate_path = match run.verdict_ref.as_deref() {
        Some(ref_path) => PathBuf::from(ref_path),
        None => {
            let default_path = eval_verdict_path_from_store_root(store_root, &run.run_id);
            if !default_path.exists() {
                let outcome = match run.latest_judge_outcome {
                    Some(JudgeOutcome::JudgeTimeout) => ResolvedJudgment::JudgeTimeout {
                        failure_reason: Some("judge_timeout".to_string()),
                    },
                    Some(JudgeOutcome::MalformedInput) => ResolvedJudgment::MalformedInput,
                    Some(JudgeOutcome::UnavailableEvidence) | Some(JudgeOutcome::Judged) => {
                        ResolvedJudgment::UnavailableEvidence
                    }
                    Some(JudgeOutcome::PendingJudgment) | None => ResolvedJudgment::PendingJudgment,
                };
                return (outcome, None);
            }
            default_path
        }
    };

    let Ok(raw) = fs::read_to_string(&candidate_path) else {
        return (ResolvedJudgment::UnavailableEvidence, None);
    };
    let Ok(verdict) = serde_json::from_str::<EvalVerdict>(&raw) else {
        return (ResolvedJudgment::UnavailableEvidence, None);
    };
    if !verdict_matches_run(&verdict, run) {
        return (ResolvedJudgment::UnavailableEvidence, None);
    }
    (resolved_from_verdict(&verdict), Some(verdict))
}

fn resolve_run_judgment(store_root: &Path, run: &EvalRun) -> ResolvedJudgment {
    resolve_run_judgment_detailed(store_root, run).0
}

fn evaluate_variant_coverage_with_manifest(
    store_root: &Path,
    plan: &EvalPlan,
    runs: &[EvalRun],
    variant: &str,
) -> (VariantEvalSummary, Vec<f64>, Vec<EvalRunEvidenceRecord>) {
    evaluate_variant_coverage_with_resolver(plan, runs, variant, |run| {
        resolve_run_judgment_detailed(store_root, run)
    })
}

fn evaluate_variant_coverage_with_resolver<F>(
    plan: &EvalPlan,
    runs: &[EvalRun],
    variant: &str,
    resolver: F,
) -> (VariantEvalSummary, Vec<f64>, Vec<EvalRunEvidenceRecord>)
where
    F: Fn(&EvalRun) -> (ResolvedJudgment, Option<EvalVerdict>),
{
    let all_variant_runs: Vec<&EvalRun> = runs
        .iter()
        .filter(|r| r.plan_id == plan.plan_id && r.variant == variant)
        .collect();

    let mut superseded_by: BTreeMap<&str, String> = BTreeMap::new();
    for run in &all_variant_runs {
        if let Some(ref prev_id) = run.supersedes_run_id {
            superseded_by.insert(prev_id.as_str(), run.run_id.clone());
        }
    }

    let active_variant_runs: Vec<&EvalRun> = all_variant_runs
        .iter()
        .copied()
        .filter(|r| !superseded_by.contains_key(r.run_id.as_str()))
        .collect();

    let observed_runs = active_variant_runs.len() as u32;
    let expected_runs = plan.runs_per_variant;
    let missing_runs = expected_runs.saturating_sub(observed_runs);
    let denominator_runs = expected_runs.max(observed_runs);

    let mut judged_runs = 0u32;
    let mut judged_pass_runs = 0u32;
    let mut judged_fail_runs = 0u32;
    let mut timed_out_runs = 0u32;
    let mut pending_runs = 0u32;
    let mut malformed_input_runs = 0u32;
    let mut unavailable_evidence_runs = 0u32;
    let mut prior_timeout_history_runs = 0u32;
    let mut scores = Vec::with_capacity(denominator_runs as usize);
    let mut manifest = Vec::with_capacity(all_variant_runs.len());

    for run in &all_variant_runs {
        let is_superseded = superseded_by.get(run.run_id.as_str()).cloned();
        let (judgment, verdict_opt) = resolver(run);
        let obs_digest = effective_observation_digest(run).unwrap_or_default();
        let (outcome_kind, effective_success) = match &judgment {
            ResolvedJudgment::Judged { success, .. } => {
                // Independent deterministic criterion failure cannot be overridden by judge success.
                let eff = *success && run.deterministic_criterion_passed != Some(false);
                (JudgeOutcome::Judged, eff)
            }
            ResolvedJudgment::JudgeTimeout { .. } => (JudgeOutcome::JudgeTimeout, false),
            ResolvedJudgment::PendingJudgment => (JudgeOutcome::PendingJudgment, false),
            ResolvedJudgment::MalformedInput => (JudgeOutcome::MalformedInput, false),
            ResolvedJudgment::UnavailableEvidence => (JudgeOutcome::UnavailableEvidence, false),
        };

        manifest.push(EvalRunEvidenceRecord {
            variant: run.variant.clone(),
            task_ref: run.task_ref.clone(),
            slot_index: effective_slot(run),
            attempt_index: run.attempt_index,
            run_id: run.run_id.clone(),
            observation_digest: obs_digest,
            trace_hash: run.trace_hash.clone(),
            verdict_id: verdict_opt.as_ref().map(|v| v.verdict_id.clone()),
            verdict_hash: verdict_opt.as_ref().map(|v| v.verdict_hash.clone()),
            outcome: outcome_kind,
            deterministic_criterion_passed: run.deterministic_criterion_passed,
            effective_success,
            superseded_by_run_id: is_superseded.clone(),
        });

        if is_superseded.is_some() {
            continue;
        }

        let had_prior_timeout = run
            .verdict_history
            .iter()
            .any(|h| h.outcome == JudgeOutcome::JudgeTimeout || h.timed_out);
        match judgment {
            ResolvedJudgment::Judged { .. } => {
                judged_runs += 1;
                if effective_success {
                    judged_pass_runs += 1;
                    scores.push(1.0);
                } else {
                    judged_fail_runs += 1;
                    scores.push(0.0);
                }
                if had_prior_timeout {
                    prior_timeout_history_runs += 1;
                }
            }
            ResolvedJudgment::JudgeTimeout { .. } => {
                timed_out_runs += 1;
                scores.push(0.0);
            }
            ResolvedJudgment::PendingJudgment => {
                pending_runs += 1;
                scores.push(0.0);
            }
            ResolvedJudgment::MalformedInput => {
                malformed_input_runs += 1;
                scores.push(0.0);
            }
            ResolvedJudgment::UnavailableEvidence => {
                unavailable_evidence_runs += 1;
                scores.push(0.0);
            }
        }
    }
    scores.extend(std::iter::repeat_n(0.0, missing_runs as usize));
    sort_evidence_manifest(&mut manifest);

    let unresolved_runs = timed_out_runs
        + pending_runs
        + malformed_input_runs
        + unavailable_evidence_runs
        + missing_runs;
    let judged_success_rate = if judged_runs == 0 {
        0.0
    } else {
        judged_pass_runs as f64 / judged_runs as f64
    };
    let complete_success_rate = if denominator_runs == 0 {
        0.0
    } else {
        judged_pass_runs as f64 / denominator_runs as f64
    };

    (
        VariantEvalSummary {
            variant: variant.to_string(),
            expected_runs,
            observed_runs,
            missing_runs,
            judged_runs,
            judged_pass_runs,
            judged_fail_runs,
            timed_out_runs,
            pending_runs,
            malformed_input_runs,
            unavailable_evidence_runs,
            unresolved_runs,
            prior_timeout_history_runs,
            denominator_runs,
            judged_success_rate,
            complete_success_rate,
        },
        scores,
        manifest,
    )
}

fn evaluate_required_case_for_variant<F>(
    plan: &EvalPlan,
    case: &RequiredEvalCase,
    runs: &[EvalRun],
    variant: &str,
    resolver: &F,
) -> RequiredCaseVariantEvidence
where
    F: Fn(&EvalRun) -> (ResolvedJudgment, Option<EvalVerdict>),
{
    let plan_id = &plan.plan_id;
    let case_runs: Vec<&EvalRun> = runs
        .iter()
        .filter(|r| r.plan_id == *plan_id && r.variant == variant && r.task_ref == case.case_id)
        .collect();

    let superseded_ids: BTreeSet<&str> = case_runs
        .iter()
        .filter_map(|r| r.supersedes_run_id.as_deref())
        .collect();

    let mut active_by_slot: BTreeMap<u32, Vec<&EvalRun>> = BTreeMap::new();
    for run in case_runs {
        if superseded_ids.contains(run.run_id.as_str()) {
            continue;
        }
        active_by_slot
            .entry(effective_slot(run))
            .or_default()
            .push(run);
    }
    for slot_runs in active_by_slot.values_mut() {
        slot_runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    }

    let mut observed_slots = 0u32;
    let mut passed_slots = 0u32;
    let mut evidence_refs = Vec::new();
    let mut issues: Vec<(&'static str, String)> = Vec::new();

    for slot in 1..=case.planned_slots {
        let Some(slot_runs) = active_by_slot.get(&slot) else {
            issues.push((
                "missing",
                format!(
                    "variant={} slot {}/{} missing for required case '{}'",
                    variant, slot, case.planned_slots, case.case_id
                ),
            ));
            continue;
        };
        observed_slots += 1;
        if slot_runs.len() > 1 {
            let ids: Vec<&str> = slot_runs.iter().map(|r| r.run_id.as_str()).collect();
            evidence_refs.push(format!("slot={slot},ambiguous_runs={}", ids.join("+")));
            issues.push((
                "incomparable",
                format!(
                    "variant={} slot {} has multiple non-superseded runs ({}) without explicit retry supersession",
                    variant,
                    slot,
                    ids.join(", ")
                ),
            ));
            continue;
        }
        let run = slot_runs[0];
        let (judgment, verdict_opt) = resolver(run);
        let obs = effective_observation_digest(run).unwrap_or_default();
        let obs_short = &obs[..obs.len().min(12)];
        let vid = verdict_opt
            .as_ref()
            .map(|v| v.verdict_id.as_str())
            .unwrap_or("none");
        evidence_refs.push(format!(
            "slot={slot},run_id={},verdict_id={vid},obs={obs_short}",
            run.run_id
        ));

        // Verify frozen fixture/criterion/input metadata comparability when declared on the run.
        if let Some(ref fv) = run.fixture_version
            && fv != &case.fixture_version
        {
            issues.push((
                "incomparable",
                format!(
                    "variant={} run '{}' fixture_version '{}' != frozen '{}'",
                    variant, run.run_id, fv, case.fixture_version
                ),
            ));
            continue;
        }
        if let Some(ref cv) = run.criterion_version
            && cv != &case.criterion_version
        {
            issues.push((
                "incomparable",
                format!(
                    "variant={} run '{}' criterion_version '{}' != frozen '{}'",
                    variant, run.run_id, cv, case.criterion_version
                ),
            ));
            continue;
        }
        if let Some(ref idg) = run.input_digest
            && idg != &case.input_digest
        {
            issues.push((
                "incomparable",
                format!(
                    "variant={} run '{}' input_digest '{}' != frozen '{}'",
                    variant, run.run_id, idg, case.input_digest
                ),
            ));
            continue;
        }
        if let Some(ref expected_holdout) = case.holdout_frozen_digest
            && run.holdout_frozen_digest.as_deref() != Some(expected_holdout.as_str())
        {
            issues.push((
                "incomparable",
                format!(
                    "EVAL_HOLDOUT_ISOLATION_VIOLATION: variant={} run '{}' holdout_frozen_digest {:?} != frozen '{}'",
                    variant, run.run_id, run.holdout_frozen_digest, expected_holdout
                ),
            ));
            continue;
        }
        if let Some(expected_policy) = case.policy_hash.as_deref().or(plan.policy_hash.as_deref())
            && run.policy_hash.as_deref() != Some(expected_policy)
        {
            issues.push((
                "incomparable",
                format!(
                    "EVAL_CONTRACT_HASH_MISMATCH: variant={} run '{}' policy_hash {:?} != frozen '{}'",
                    variant, run.run_id, run.policy_hash, expected_policy
                ),
            ));
            continue;
        }
        if let Some(expected_compiler) = case
            .compiler_hash
            .as_deref()
            .or(plan.compiler_hash.as_deref())
            && run.compiler_hash.as_deref() != Some(expected_compiler)
        {
            issues.push((
                "incomparable",
                format!(
                    "EVAL_CONTRACT_HASH_MISMATCH: variant={} run '{}' compiler_hash {:?} != frozen '{}'",
                    variant, run.run_id, run.compiler_hash, expected_compiler
                ),
            ));
            continue;
        }
        if let Some(expected_tests) = case
            .test_suite_hash
            .as_deref()
            .or(plan.test_suite_hash.as_deref())
            && run.test_suite_hash.as_deref() != Some(expected_tests)
        {
            issues.push((
                "incomparable",
                format!(
                    "EVAL_CONTRACT_HASH_MISMATCH: variant={} run '{}' test_suite_hash {:?} != frozen '{}'",
                    variant, run.run_id, run.test_suite_hash, expected_tests
                ),
            ));
            continue;
        }
        if plan.execution_mode == Some(EvalExecutionMode::DeterministicOfflineReplay)
            && (run.execution_mode != Some(EvalExecutionMode::DeterministicOfflineReplay)
                || run.external_state_mode != Some(ExternalStateMode::MockedDeterministic))
        {
            issues.push((
                "incomparable",
                format!(
                    "EVAL_DETERMINISM_CLAIM_INVALID: variant={} run '{}' execution_mode={:?} external_state_mode={:?} cannot satisfy deterministic_offline_replay plan",
                    variant, run.run_id, run.execution_mode, run.external_state_mode
                ),
            ));
            continue;
        }

        match judgment {
            ResolvedJudgment::JudgeTimeout { failure_reason } => {
                issues.push((
                    "timed_out",
                    format!(
                        "variant={} run '{}' timed out ({})",
                        variant,
                        run.run_id,
                        failure_reason.unwrap_or_else(|| "judge_timeout".to_string())
                    ),
                ));
            }
            ResolvedJudgment::PendingJudgment => {
                issues.push((
                    "pending",
                    format!("variant={} run '{}' awaits judgment", variant, run.run_id),
                ));
            }
            ResolvedJudgment::MalformedInput => {
                issues.push((
                    "malformed_input",
                    format!(
                        "variant={} run '{}' has malformed judge input",
                        variant, run.run_id
                    ),
                ));
            }
            ResolvedJudgment::UnavailableEvidence => {
                issues.push((
                    "unavailable_evidence",
                    format!(
                        "variant={} run '{}' has unavailable or tampered evidence",
                        variant, run.run_id
                    ),
                ));
            }
            ResolvedJudgment::Judged {
                success: judge_success,
                failure_reason,
            } => {
                if run.deterministic_criterion_passed == Some(false) {
                    issues.push((
                        "criterion_failed",
                        format!(
                            "variant={} run '{}' failed independent deterministic criterion (judge_success={})",
                            variant, run.run_id, judge_success
                        ),
                    ));
                } else if case.independent_criterion && run.deterministic_criterion_passed.is_none()
                {
                    issues.push((
                        "unavailable_evidence",
                        format!(
                            "variant={} run '{}' missing required independent deterministic criterion result",
                            variant, run.run_id
                        ),
                    ));
                } else if !judge_success {
                    issues.push((
                        "fail",
                        format!(
                            "variant={} run '{}' failed judgment ({})",
                            variant,
                            run.run_id,
                            failure_reason
                                .or_else(|| run.failure_reason.clone())
                                .unwrap_or_else(|| "judge_failed".to_string())
                        ),
                    ));
                } else {
                    passed_slots += 1;
                }
            }
        }
    }

    let status = if issues.is_empty() && passed_slots == case.planned_slots {
        "pass".to_string()
    } else {
        // Deterministic precedence for aggregate status reporting.
        let priority = |kind: &str| -> u8 {
            match kind {
                "incomparable" => 0,
                "unavailable_evidence" => 1,
                "timed_out" => 2,
                "malformed_input" => 3,
                "pending" => 4,
                "missing" => 5,
                "criterion_failed" => 6,
                "fail" => 7,
                _ => 8,
            }
        };
        issues.sort_by(|a, b| {
            priority(a.0)
                .cmp(&priority(b.0))
                .then_with(|| a.1.cmp(&b.1))
        });
        issues[0].0.to_string()
    };
    let detail = if issues.is_empty() {
        None
    } else {
        Some(
            issues
                .iter()
                .map(|(_, msg)| msg.as_str())
                .collect::<Vec<_>>()
                .join("; "),
        )
    };

    RequiredCaseVariantEvidence {
        status,
        expected_slots: case.planned_slots,
        observed_slots,
        passed_slots,
        evidence_refs,
        detail,
    }
}

fn evaluate_required_cases(
    store_root: &Path,
    plan: &EvalPlan,
    runs: &[EvalRun],
    baseline_variant: &str,
    candidate_variant: &str,
) -> Vec<RequiredCaseEvaluation> {
    evaluate_required_cases_with_resolver(plan, runs, baseline_variant, candidate_variant, |run| {
        resolve_run_judgment_detailed(store_root, run)
    })
}

fn evaluate_required_cases_with_resolver<F>(
    plan: &EvalPlan,
    runs: &[EvalRun],
    baseline_variant: &str,
    candidate_variant: &str,
    resolver: F,
) -> Vec<RequiredCaseEvaluation>
where
    F: Fn(&EvalRun) -> (ResolvedJudgment, Option<EvalVerdict>),
{
    let mut cases = plan.required_cases.clone();
    cases.sort_by(|a, b| a.case_id.cmp(&b.case_id));

    let is_unresolved = |status: &str| -> bool {
        matches!(
            status,
            "missing" | "timed_out" | "pending" | "malformed_input" | "unavailable_evidence"
        )
    };

    cases
        .into_iter()
        .map(|case| {
            let base = evaluate_required_case_for_variant(
                plan,
                &case,
                runs,
                baseline_variant,
                &resolver,
            );
            let cand = evaluate_required_case_for_variant(
                plan,
                &case,
                runs,
                candidate_variant,
                &resolver,
            );
            let base_ref = if base.evidence_refs.is_empty() {
                "none".to_string()
            } else {
                base.evidence_refs.join(";")
            };
            let cand_ref = if cand.evidence_refs.is_empty() {
                "none".to_string()
            } else {
                cand.evidence_refs.join(";")
            };
            let holdout_prefix = if case.partition == Some(EvalCasePartition::Holdout) {
                "EVAL_HOLDOUT_CASE_FAILED: "
            } else {
                ""
            };

            let (decision, passed, reason) = if base.status == "incomparable"
                || cand.status == "incomparable"
            {
                let detail = cand
                    .detail
                    .as_deref()
                    .or(base.detail.as_deref())
                    .unwrap_or("incomparable case metadata");
                (
                    "incomparable".to_string(),
                    false,
                    Some(format!(
                        "{holdout_prefix}EVAL_REQUIRED_CASE_INCOMPARABLE: required case '{}' is incomparable ({detail}; baseline=[{base_ref}], candidate=[{cand_ref}])",
                        case.case_id
                    )),
                )
            } else if is_unresolved(&base.status) || is_unresolved(&cand.status) {
                let detail = cand
                    .detail
                    .as_deref()
                    .or(base.detail.as_deref())
                    .unwrap_or("unresolved required case");
                (
                    "unresolved".to_string(),
                    false,
                    Some(format!(
                        "{holdout_prefix}EVAL_REQUIRED_CASE_UNRESOLVED: required case '{}' unresolved (baseline_status={}, candidate_status={}; {detail}; baseline=[{base_ref}], candidate=[{cand_ref}])",
                        case.case_id, base.status, cand.status
                    )),
                )
            } else if cand.status == "criterion_failed" {
                let detail = cand
                    .detail
                    .as_deref()
                    .unwrap_or("independent deterministic criterion failed");
                (
                    "criterion_failed".to_string(),
                    false,
                    Some(format!(
                        "{holdout_prefix}EVAL_REQUIRED_CASE_CRITERION_FAILED: required case '{}' failed independent deterministic criterion ({detail}; baseline=[{base_ref}], candidate=[{cand_ref}])",
                        case.case_id
                    )),
                )
            } else if base.status == "pass" && cand.status == "pass" {
                if case.require_failing_baseline == Some(true) {
                    (
                        "baseline_did_not_fail".to_string(),
                        false,
                        Some(format!(
                            "EVAL_REGRESSION_BASELINE_DID_NOT_FAIL: required regression case '{}' passed on baseline and therefore did not reproduce the observed failure (baseline=[{base_ref}], candidate=[{cand_ref}])",
                            case.case_id
                        )),
                    )
                } else {
                    ("pass".to_string(), true, None)
                }
            } else if base.status == "pass" && cand.status != "pass" {
                let detail = cand
                    .detail
                    .as_deref()
                    .unwrap_or("candidate failed required case");
                (
                    "regressed".to_string(),
                    false,
                    Some(format!(
                        "{holdout_prefix}EVAL_REQUIRED_CASE_REGRESSED: required case '{}' regressed (baseline=pass -> candidate={}; {detail}; baseline=[{base_ref}], candidate=[{cand_ref}])",
                        case.case_id, cand.status
                    )),
                )
            } else if base.status != "pass" && cand.status != "pass" {
                let detail = cand
                    .detail
                    .as_deref()
                    .or(base.detail.as_deref())
                    .unwrap_or("required case failed in both baseline and candidate");
                (
                    "failed_both".to_string(),
                    false,
                    Some(format!(
                        "{holdout_prefix}EVAL_REQUIRED_CASE_FAILED_BOTH: required case '{}' failed in both baseline ({}) and candidate ({}) ({detail}; baseline=[{base_ref}], candidate=[{cand_ref}])",
                        case.case_id, base.status, cand.status
                    )),
                )
            } else {
                // Baseline failed (or failed criterion) and candidate passed all required slots.
                ("fixed".to_string(), true, None)
            };

            RequiredCaseEvaluation {
                case_id: case.case_id,
                fixture_version: case.fixture_version,
                criterion_version: case.criterion_version,
                input_digest: case.input_digest,
                planned_slots: case.planned_slots,
                independent_criterion: case.independent_criterion,
                partition: case.partition,
                holdout_frozen_digest: case.holdout_frozen_digest,
                baseline: base,
                candidate: cand,
                decision,
                passed,
                reason,
            }
        })
        .collect()
}

fn bootstrap_delta_ci(
    baseline: &[f64],
    candidate: &[f64],
    iterations: usize,
    seed: u64,
) -> (f64, f64) {
    let n_b = baseline.len();
    let n_c = candidate.len();
    if n_b == 0 || n_c == 0 || iterations == 0 {
        return (0.0, 0.0);
    }

    let mut state = seed.max(1);
    let mut samples = Vec::with_capacity(iterations);

    for _ in 0..iterations {
        let mut b_sum = 0.0;
        let mut c_sum = 0.0;
        for _ in 0..n_b {
            state = xorshift64(state);
            let idx = (state as usize) % n_b;
            b_sum += baseline[idx];
        }
        for _ in 0..n_c {
            state = xorshift64(state);
            let idx = (state as usize) % n_c;
            c_sum += candidate[idx];
        }
        samples.push((c_sum / n_c as f64) - (b_sum / n_b as f64));
    }

    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let low_idx = ((iterations as f64) * 0.025).floor() as usize;
    let high_idx = ((iterations as f64) * 0.975).ceil() as usize;
    let hi = high_idx.min(iterations.saturating_sub(1));
    (samples[low_idx.min(hi)], samples[hi])
}

fn xorshift64(mut x: u64) -> u64 {
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    x
}

fn classify_failure(reason: &str) -> String {
    let r = reason.to_ascii_lowercase();
    if r.contains("captcha") || r.contains("cloudflare") {
        return "captcha_or_bot_protection".to_string();
    }
    if r.contains("timeout") || r.contains("timed out") {
        return "timeout_or_latency".to_string();
    }
    if r.contains("selector") || r.contains("element") || r.contains("dom") {
        return "selector_or_dom_drift".to_string();
    }
    if r.contains("auth") || r.contains("login") || r.contains("permission") {
        return "auth_or_permission".to_string();
    }
    if r.contains("network") || r.contains("dns") || r.contains("connection") {
        return "network_or_service".to_string();
    }
    "other".to_string()
}

fn normalize_status(status: &str) -> Result<String, error::DecapodError> {
    match status {
        "pass" | "fail" => Ok(status.to_string()),
        _ => Err(error::DecapodError::ValidationError(format!(
            "invalid status '{status}': expected pass|fail"
        ))),
    }
}

fn parse_kv_pairs(
    raw: &[String],
    flag: &str,
) -> Result<BTreeMap<String, String>, error::DecapodError> {
    let mut out = BTreeMap::new();
    for entry in raw {
        let mut parts = entry.splitn(2, '=');
        let key = parts.next().unwrap_or_default().trim();
        let val = parts.next().unwrap_or_default().trim();
        if key.is_empty() || val.is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "invalid {flag} entry '{entry}': expected key=value"
            )));
        }
        out.insert(key.to_string(), val.to_string());
    }
    Ok(out)
}

fn write_json<T: Serialize>(path: PathBuf, value: &T) -> Result<String, error::DecapodError> {
    if let Some(parent) = path.parent() {
        crate::core::fs_permissions::ensure_private_dir(parent)
            .map_err(error::DecapodError::IoError)?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to serialize eval artifact: {e}"))
    })?;
    crate::core::fs_permissions::write_private(&path, bytes)
        .map_err(error::DecapodError::IoError)?;
    Ok(path.to_string_lossy().to_string())
}

fn hash_json(value: &serde_json::Value) -> Result<String, error::DecapodError> {
    let bytes = serde_json::to_vec(value).map_err(|e| {
        error::DecapodError::ValidationError(format!("failed to canonicalize eval JSON: {e}"))
    })?;
    Ok(hash_bytes(&bytes))
}

fn hash_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn load_plan(store: &Store, plan_id: &str) -> Result<EvalPlan, error::DecapodError> {
    load_plan_from_store_root(&store.root, plan_id)
}

fn load_plan_from_store_root(
    store_root: &Path,
    plan_id: &str,
) -> Result<EvalPlan, error::DecapodError> {
    load_json(
        eval_plan_path_from_store_root(store_root, plan_id),
        "EVAL_PLAN",
    )
}

fn load_run(store: &Store, run_id: &str) -> Result<EvalRun, error::DecapodError> {
    load_json(eval_run_path(store, run_id), "EVAL_RUN")
}

fn load_aggregate(store: &Store, aggregate_id: &str) -> Result<EvalAggregate, error::DecapodError> {
    load_json(eval_aggregate_path(store, aggregate_id), "EVAL_AGGREGATE")
}

fn load_aggregate_from_store_root(
    store_root: &Path,
    aggregate_id: &str,
) -> Result<EvalAggregate, error::DecapodError> {
    load_json(
        eval_aggregate_path_from_store_root(store_root, aggregate_id),
        "EVAL_AGGREGATE",
    )
}

fn load_json<T: for<'de> Deserialize<'de>>(
    path: PathBuf,
    kind: &str,
) -> Result<T, error::DecapodError> {
    let raw = fs::read_to_string(&path).map_err(error::DecapodError::IoError)?;
    serde_json::from_str(&raw).map_err(|e| {
        error::DecapodError::ValidationError(format!(
            "invalid {} artifact {}: {}",
            kind,
            path.display(),
            e
        ))
    })
}

fn load_all_runs_for_plan_from_store_root(
    store_root: &Path,
    plan_id: &str,
) -> Result<Vec<EvalRun>, error::DecapodError> {
    let mut runs = Vec::new();
    let dir = eval_runs_dir_from_store_root(store_root);
    if !dir.exists() {
        return Ok(runs);
    }
    for entry in fs::read_dir(dir).map_err(error::DecapodError::IoError)? {
        let entry = entry.map_err(error::DecapodError::IoError)?;
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let run: EvalRun = load_json(path, "EVAL_RUN")?;
        if run.plan_id == plan_id {
            runs.push(run);
        }
    }
    runs.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    Ok(runs)
}

fn eval_root(store: &Store) -> PathBuf {
    store.root.join("eval")
}

fn eval_root_from_store_root(store_root: &Path) -> PathBuf {
    store_root.join("eval")
}

fn eval_plan_path(store: &Store, plan_id: &str) -> PathBuf {
    eval_plan_path_from_store_root(&store.root, plan_id)
}

fn eval_plan_path_from_store_root(store_root: &Path, plan_id: &str) -> PathBuf {
    eval_root_from_store_root(store_root)
        .join("plans")
        .join(format!("{plan_id}.json"))
}

fn eval_runs_dir(store: &Store) -> PathBuf {
    eval_runs_dir_from_store_root(&store.root)
}

fn eval_runs_dir_from_store_root(store_root: &Path) -> PathBuf {
    eval_root_from_store_root(store_root).join("runs")
}

fn eval_run_path(store: &Store, run_id: &str) -> PathBuf {
    eval_runs_dir(store).join(format!("{run_id}.json"))
}

fn eval_trace_path(store: &Store, trace_id: &str) -> PathBuf {
    eval_root(store)
        .join("traces")
        .join(format!("{trace_id}.json"))
}

fn eval_verdicts_dir(store: &Store) -> PathBuf {
    eval_root(store).join("verdicts")
}

fn eval_verdict_path(store: &Store, run_id: &str) -> PathBuf {
    eval_verdict_path_from_store_root(&store.root, run_id)
}

fn eval_verdict_path_from_store_root(store_root: &Path, run_id: &str) -> PathBuf {
    eval_root_from_store_root(store_root)
        .join("verdicts")
        .join(format!("{run_id}.json"))
}

fn eval_verdict_history_path(store: &Store, run_id: &str, judge_attempt: u32) -> PathBuf {
    eval_verdicts_dir(store)
        .join("history")
        .join(format!("{run_id}__attempt_{judge_attempt}.json"))
}

fn eval_aggregate_path(store: &Store, aggregate_id: &str) -> PathBuf {
    eval_root(store)
        .join("aggregates")
        .join(format!("{aggregate_id}.json"))
}

fn eval_aggregate_path_from_store_root(store_root: &Path, aggregate_id: &str) -> PathBuf {
    eval_root_from_store_root(store_root)
        .join("aggregates")
        .join(format!("{aggregate_id}.json"))
}

fn eval_bucket_path(store: &Store, plan_id: &str, variant: &str) -> PathBuf {
    eval_root(store)
        .join("failure_buckets")
        .join(format!("{plan_id}_{variant}.json"))
}

fn eval_gate_requirement_path(store: &Store) -> PathBuf {
    eval_root(store).join("gate.required.json")
}

fn eval_gate_requirement_path_from_store_root(store_root: &Path) -> PathBuf {
    eval_root_from_store_root(store_root).join("gate.required.json")
}

// ---------------------------------------------------------------------------
// #2696 Regression Scenario Fixture Proposal, Advisory Grader Sensitivity,
// Execution Mode Honesty, and Exact-Subject Regression Proof Verification
// ---------------------------------------------------------------------------

pub const REGRESSION_SCENARIO_FIXTURE_SCHEMA: &str = "decapod.eval-regression-fixture-proposal.v1";
pub const REGRESSION_PROOF_SCHEMA: &str = "decapod.eval-regression-proof.v1";
pub const MAX_SCENARIO_FIXTURE_BYTES: usize = 64 * 1024;
pub const MAX_SCENARIO_TEXT_BYTES: usize = 2_048;
pub const MAX_SCENARIO_CASES: usize = 32;
pub const MAX_SCENARIO_MOCK_TOOLS: usize = 32;
pub const MAX_SCENARIO_CHECKS: usize = 32;

const FORBIDDEN_SCENARIO_TRANSCRIPT_MARKERS: &[&str] = &[
    "<|im_start|>",
    "<|im_end|>",
    "BEGIN RAW TRANSCRIPT",
    "--- CONVERSATION LOG ---",
    "\"role\":\"assistant\"",
    "\"role\": \"assistant\"",
    "\"role\":\"user\"",
    "\"role\": \"user\"",
];

const FORBIDDEN_HIDDEN_REASONING_MARKERS: &[&str] = &[
    "<thinking>",
    "</thinking>",
    "<redacted_thinking>",
    "BEGIN HIDDEN REASONING",
    "\"reasoning_content\"",
    "\"thinking\":",
    "chain_of_thought:",
];

const FORBIDDEN_PRIVATE_SOURCE_MARKERS: &[&str] = &[
    "BEGIN PRIVATE SOURCE",
    "PROPRIETARY SOURCE",
    "CONFIDENTIAL SOURCE",
    "// PRIVATE_SOURCE_COPY",
    "DO NOT DISTRIBUTE — PRIVATE SOURCE",
];

const SELF_SERVING_ASSERTION_MARKERS: &[&str] = &[
    "agent_notes",
    "self_report",
    "status_flag_only",
    "agent_claims_pass",
    "trust_model_output",
    "judge_only",
    "prose_only",
];

/// Bounded deterministic mock definition for an external tool result during offline replay (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MockExternalToolSpec {
    pub tool_name: String,
    pub request_digest: String,
    pub mock_status: String,
    pub mock_result_summary: String,
    pub deterministic: bool,
}

/// Deterministic independent check bound to independently observable effects (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DeterministicCheckSpec {
    pub check_id: String,
    pub criterion_version: String,
    pub command_or_verifier: String,
    pub expected_observable_effects: Vec<String>,
    pub independent_of_agent_self_report: bool,
}

/// Bounded case entry inside a proposed regression scenario fixture (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScenarioCaseSpec {
    pub case_id: String,
    pub partition: EvalCasePartition,
    pub required: bool,
    pub fixture_version: String,
    pub criterion_version: String,
    pub input_digest: String,
    #[serde(default = "default_planned_slots")]
    pub planned_slots: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout_frozen_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault_vector: Option<String>,
    pub description: String,
}

/// Input bundle constructed from an authorized redacted observation/trace to propose a bounded
/// regression scenario fixture (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegressionScenarioFixtureInput {
    pub proposal_id: String,
    pub source_observation_ref: String,
    pub source_trace_hash: String,
    pub source_repo: String,
    pub source_revision: String,
    pub subject_digest: String,
    pub intent_summary: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    pub execution_mode: EvalExecutionMode,
    pub external_state_mode: ExternalStateMode,
    #[serde(default)]
    pub bounded_inputs: BTreeMap<String, String>,
    pub initial_state_digest: String,
    #[serde(default)]
    pub initial_state_entries: BTreeMap<String, String>,
    #[serde(default)]
    pub mock_external_tools: Vec<MockExternalToolSpec>,
    #[serde(default)]
    pub deterministic_checks: Vec<DeterministicCheckSpec>,
    #[serde(default)]
    pub cases: Vec<ScenarioCaseSpec>,
    #[serde(default)]
    pub expected_observable_effects: Vec<String>,
    pub policy_hash: String,
    pub compiler_hash: String,
    pub test_suite_hash: String,
    #[serde(default)]
    pub replay_fidelity_limits: Vec<String>,
    #[serde(default)]
    pub redacted_omissions: Vec<String>,
}

/// Finding emitted when inspecting a proposed scenario fixture for weak or self-serving assertions (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TestWeaknessFinding {
    pub code: String,
    pub blocking: bool,
    pub target: String,
    pub detail: String,
}

/// Proposal-only bounded regression scenario fixture generated from a redacted observation/trace (#2696).
/// Never auto-applied; never grants readiness or authority; requires existing governance admission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegressionScenarioFixtureProposal {
    pub schema_version: String,
    pub proposal_id: String,
    pub proposal_only: bool,
    pub auto_applied: bool,
    pub grants_readiness: bool,
    pub grants_authority: bool,
    pub requires_governance_admission: bool,
    pub source_observation_ref: String,
    pub source_trace_hash: String,
    pub source_repo: String,
    pub source_revision: String,
    pub subject_digest: String,
    pub intent_summary: String,
    pub constraints: Vec<String>,
    pub execution_mode: EvalExecutionMode,
    pub external_state_mode: ExternalStateMode,
    pub bounded_inputs: BTreeMap<String, String>,
    pub initial_state_digest: String,
    pub initial_state_entries: BTreeMap<String, String>,
    pub mock_external_tools: Vec<MockExternalToolSpec>,
    pub deterministic_checks: Vec<DeterministicCheckSpec>,
    pub required_cases: Vec<ScenarioCaseSpec>,
    pub optional_cases: Vec<ScenarioCaseSpec>,
    pub expected_observable_effects: Vec<String>,
    pub policy_hash: String,
    pub compiler_hash: String,
    pub test_suite_hash: String,
    pub replay_fidelity_limits: Vec<String>,
    pub redacted_omissions: Vec<String>,
    pub weakness_findings: Vec<TestWeaknessFinding>,
    pub created_at: String,
    pub fixture_digest: String,
}

fn check_redacted_scenario_text(field: &str, value: &str) -> Result<(), error::DecapodError> {
    if value.len() > MAX_SCENARIO_TEXT_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_PRIVATE_SOURCE_FORBIDDEN: field '{field}' ({} bytes) exceeds bounded field cap ({MAX_SCENARIO_TEXT_BYTES} bytes)",
            value.len()
        )));
    }
    if value
        .bytes()
        .any(|b| b == 0 || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) || b == 0x7f)
    {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_MALFORMED: field '{field}' contains disallowed control bytes"
        )));
    }
    for marker in FORBIDDEN_SCENARIO_TRANSCRIPT_MARKERS {
        if value.contains(marker) {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_RAW_TRANSCRIPT_FORBIDDEN: field '{field}' contains raw transcript marker '{marker}'"
            )));
        }
    }
    let lower = value.to_ascii_lowercase();
    if lower.contains("user:") && lower.contains("assistant:") {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_RAW_TRANSCRIPT_FORBIDDEN: field '{field}' embeds raw multi-turn transcript text"
        )));
    }
    for marker in FORBIDDEN_HIDDEN_REASONING_MARKERS {
        if value.contains(marker) || lower.contains(&marker.to_ascii_lowercase()) {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_HIDDEN_REASONING_FORBIDDEN: field '{field}' contains hidden reasoning marker '{marker}'"
            )));
        }
    }
    for marker in FORBIDDEN_PRIVATE_SOURCE_MARKERS {
        if value.contains(marker) || lower.contains(&marker.to_ascii_lowercase()) {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_PRIVATE_SOURCE_FORBIDDEN: field '{field}' contains private source marker '{marker}'"
            )));
        }
    }
    if value.lines().count() > 12 {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_PRIVATE_SOURCE_FORBIDDEN: field '{field}' spans {} lines (> 12); copy digests/summaries instead of private source blocks",
            value.lines().count()
        )));
    }
    if crate::core::trace::redact_string(value) != value
        || crate::core::db_maintenance::redact_secrets(value) != value
        || crate::core::trust_egress::scan_for_credential_leaks(value, &[]).is_err()
    {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SECRET_FORBIDDEN: field '{field}' contains unredacted secret or credential material"
        )));
    }
    Ok(())
}

fn compute_scenario_fixture_digest(
    p: &RegressionScenarioFixtureProposal,
) -> Result<String, error::DecapodError> {
    hash_json(&serde_json::json!({
        "schema_version": p.schema_version,
        "proposal_id": p.proposal_id,
        "proposal_only": p.proposal_only,
        "auto_applied": p.auto_applied,
        "grants_readiness": p.grants_readiness,
        "grants_authority": p.grants_authority,
        "requires_governance_admission": p.requires_governance_admission,
        "source_observation_ref": p.source_observation_ref,
        "source_trace_hash": p.source_trace_hash,
        "source_repo": p.source_repo,
        "source_revision": p.source_revision,
        "subject_digest": p.subject_digest,
        "intent_summary": p.intent_summary,
        "constraints": p.constraints,
        "execution_mode": p.execution_mode,
        "external_state_mode": p.external_state_mode,
        "bounded_inputs": p.bounded_inputs,
        "initial_state_digest": p.initial_state_digest,
        "initial_state_entries": p.initial_state_entries,
        "mock_external_tools": p.mock_external_tools,
        "deterministic_checks": p.deterministic_checks,
        "required_cases": p.required_cases,
        "optional_cases": p.optional_cases,
        "expected_observable_effects": p.expected_observable_effects,
        "policy_hash": p.policy_hash,
        "compiler_hash": p.compiler_hash,
        "test_suite_hash": p.test_suite_hash,
        "replay_fidelity_limits": p.replay_fidelity_limits,
        "redacted_omissions": p.redacted_omissions,
        "weakness_findings": p.weakness_findings,
    }))
}

/// Inspect a proposed regression scenario fixture for weak or self-serving agent assertions (#2696).
pub fn inspect_fixture_test_weakness(
    proposal: &RegressionScenarioFixtureProposal,
) -> Vec<TestWeaknessFinding> {
    let mut findings = Vec::new();
    if proposal.deterministic_checks.is_empty() {
        findings.push(TestWeaknessFinding {
            code: "MISSING_DETERMINISTIC_CHECK".to_string(),
            blocking: true,
            target: "deterministic_checks".to_string(),
            detail: "Scenario fixture declares no deterministic independent check".to_string(),
        });
    }
    for check in &proposal.deterministic_checks {
        if !check.independent_of_agent_self_report {
            findings.push(TestWeaknessFinding {
                code: "SELF_SERVING_AGENT_ASSERTION".to_string(),
                blocking: true,
                target: check.check_id.clone(),
                detail: format!(
                    "Check '{}' is marked dependent on agent self-report rather than independent observation",
                    check.check_id
                ),
            });
        }
        let verifier_lc = check.command_or_verifier.to_ascii_lowercase();
        if SELF_SERVING_ASSERTION_MARKERS
            .iter()
            .any(|m| verifier_lc.contains(m))
        {
            findings.push(TestWeaknessFinding {
                code: "SELF_SERVING_AGENT_ASSERTION".to_string(),
                blocking: true,
                target: check.check_id.clone(),
                detail: format!(
                    "Check '{}' verifier '{}' relies on self-serving agent assertion or model-only output",
                    check.check_id, check.command_or_verifier
                ),
            });
        }
        if check.expected_observable_effects.is_empty() {
            findings.push(TestWeaknessFinding {
                code: "MISSING_OBSERVABLE_EFFECT".to_string(),
                blocking: true,
                target: check.check_id.clone(),
                detail: format!(
                    "Check '{}' declares no independently observable expected effects",
                    check.check_id
                ),
            });
        } else {
            for eff in &check.expected_observable_effects {
                let eff_lc = eff.to_ascii_lowercase();
                if SELF_SERVING_ASSERTION_MARKERS
                    .iter()
                    .any(|m| eff_lc.contains(m))
                {
                    findings.push(TestWeaknessFinding {
                        code: "SELF_SERVING_AGENT_ASSERTION".to_string(),
                        blocking: true,
                        target: check.check_id.clone(),
                        detail: format!(
                            "Check '{}' expected effect '{}' relies on agent self-report",
                            check.check_id, eff
                        ),
                    });
                }
            }
        }
    }
    if proposal.expected_observable_effects.is_empty() {
        findings.push(TestWeaknessFinding {
            code: "MISSING_OBSERVABLE_EFFECT".to_string(),
            blocking: true,
            target: "expected_observable_effects".to_string(),
            detail: "Scenario fixture declares no top-level independently observable effects"
                .to_string(),
        });
    }
    let has_required_regression = proposal
        .required_cases
        .iter()
        .any(|c| c.partition == EvalCasePartition::Regression);
    if !has_required_regression {
        findings.push(TestWeaknessFinding {
            code: "NO_REQUIRED_REGRESSION_CASE".to_string(),
            blocking: true,
            target: "required_cases".to_string(),
            detail: "Scenario fixture must contain at least one required regression case"
                .to_string(),
        });
    }
    for c in proposal
        .required_cases
        .iter()
        .chain(proposal.optional_cases.iter())
    {
        if c.partition == EvalCasePartition::Holdout && c.holdout_frozen_digest.is_none() {
            findings.push(TestWeaknessFinding {
                code: "UNFROZEN_HOLDOUT".to_string(),
                blocking: true,
                target: c.case_id.clone(),
                detail: format!(
                    "Holdout case '{}' lacks a frozen holdout digest independent of repair",
                    c.case_id
                ),
            });
        }
    }
    let has_adversarial_or_holdout = proposal.required_cases.iter().any(|c| {
        matches!(
            c.partition,
            EvalCasePartition::Adversarial | EvalCasePartition::Holdout
        )
    });
    if !has_adversarial_or_holdout {
        findings.push(TestWeaknessFinding {
            code: "MISSING_ADVERSARIAL_OR_HOLDOUT_COVERAGE".to_string(),
            blocking: false,
            target: "required_cases".to_string(),
            detail: "Scenario fixture contains no required adversarial or frozen holdout case"
                .to_string(),
        });
    }
    if proposal.execution_mode == EvalExecutionMode::DeterministicOfflineReplay
        && proposal
            .mock_external_tools
            .iter()
            .any(|m| !m.deterministic)
    {
        findings.push(TestWeaknessFinding {
            code: "NONDETERMINISTIC_MOCK_IN_OFFLINE_REPLAY".to_string(),
            blocking: true,
            target: "mock_external_tools".to_string(),
            detail: "Offline deterministic replay fixture contains a non-deterministic tool mock"
                .to_string(),
        });
    }
    findings
}

/// Build a bounded, redacted, proposal-only regression scenario fixture from an authorized
/// redacted observation/trace input (#2696).
///
/// Strictly side-effect-free: never writes plans, never modifies governance state, and always
/// emits `proposal_only = true`, `auto_applied = false`, `grants_readiness = false`.
pub fn propose_regression_scenario_fixture(
    input: RegressionScenarioFixtureInput,
) -> Result<RegressionScenarioFixtureProposal, error::DecapodError> {
    validate_execution_and_external_state(
        Some(input.execution_mode),
        Some(input.external_state_mode),
    )?;

    for (name, val) in [
        ("proposal_id", input.proposal_id.as_str()),
        (
            "source_observation_ref",
            input.source_observation_ref.as_str(),
        ),
        ("source_trace_hash", input.source_trace_hash.as_str()),
        ("source_repo", input.source_repo.as_str()),
        ("source_revision", input.source_revision.as_str()),
        ("subject_digest", input.subject_digest.as_str()),
        ("intent_summary", input.intent_summary.as_str()),
        ("initial_state_digest", input.initial_state_digest.as_str()),
        ("policy_hash", input.policy_hash.as_str()),
        ("compiler_hash", input.compiler_hash.as_str()),
        ("test_suite_hash", input.test_suite_hash.as_str()),
    ] {
        if val.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_MALFORMED: required field '{name}' must be non-empty"
            )));
        }
        check_redacted_scenario_text(name, val)?;
    }

    // Validate exact commit SHA format (SHA-1 40-hex or SHA-256 64-hex).
    let (validated_rev, _) =
        crate::core::causal_graph::validate_commit_sha(&input.source_revision, None)?;

    if input.cases.len() > MAX_SCENARIO_CASES {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SIZE_EXCEEDED: cases count ({}) exceeds limit ({MAX_SCENARIO_CASES})",
            input.cases.len()
        )));
    }
    if input.mock_external_tools.len() > MAX_SCENARIO_MOCK_TOOLS {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SIZE_EXCEEDED: mock_external_tools count ({}) exceeds limit ({MAX_SCENARIO_MOCK_TOOLS})",
            input.mock_external_tools.len()
        )));
    }
    if input.deterministic_checks.len() > MAX_SCENARIO_CHECKS {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SIZE_EXCEEDED: deterministic_checks count ({}) exceeds limit ({MAX_SCENARIO_CHECKS})",
            input.deterministic_checks.len()
        )));
    }

    for (idx, c) in input.constraints.iter().enumerate() {
        check_redacted_scenario_text(&format!("constraints[{idx}]"), c)?;
    }
    for (k, v) in &input.bounded_inputs {
        check_redacted_scenario_text(&format!("bounded_inputs.key({k})"), k)?;
        check_redacted_scenario_text(&format!("bounded_inputs[{k}]"), v)?;
    }
    for (k, v) in &input.initial_state_entries {
        check_redacted_scenario_text(&format!("initial_state_entries.key({k})"), k)?;
        check_redacted_scenario_text(&format!("initial_state_entries[{k}]"), v)?;
    }
    for (idx, eff) in input.expected_observable_effects.iter().enumerate() {
        check_redacted_scenario_text(&format!("expected_observable_effects[{idx}]"), eff)?;
    }
    for (idx, lim) in input.replay_fidelity_limits.iter().enumerate() {
        check_redacted_scenario_text(&format!("replay_fidelity_limits[{idx}]"), lim)?;
    }
    for (idx, om) in input.redacted_omissions.iter().enumerate() {
        check_redacted_scenario_text(&format!("redacted_omissions[{idx}]"), om)?;
    }
    for m in &input.mock_external_tools {
        if m.tool_name.trim().is_empty()
            || m.request_digest.trim().is_empty()
            || m.mock_status.trim().is_empty()
        {
            return Err(error::DecapodError::ValidationError(
                "EVAL_FIXTURE_MALFORMED: mock_external_tools entries require non-empty tool_name, request_digest, and mock_status".to_string(),
            ));
        }
        check_redacted_scenario_text("mock.tool_name", &m.tool_name)?;
        check_redacted_scenario_text("mock.request_digest", &m.request_digest)?;
        check_redacted_scenario_text("mock.mock_status", &m.mock_status)?;
        check_redacted_scenario_text("mock.mock_result_summary", &m.mock_result_summary)?;
    }
    for chk in &input.deterministic_checks {
        if chk.check_id.trim().is_empty()
            || chk.criterion_version.trim().is_empty()
            || chk.command_or_verifier.trim().is_empty()
        {
            return Err(error::DecapodError::ValidationError(
                "EVAL_FIXTURE_MALFORMED: deterministic_checks entries require non-empty check_id, criterion_version, and command_or_verifier".to_string(),
            ));
        }
        check_redacted_scenario_text("check.check_id", &chk.check_id)?;
        check_redacted_scenario_text("check.criterion_version", &chk.criterion_version)?;
        check_redacted_scenario_text("check.command_or_verifier", &chk.command_or_verifier)?;
        for eff in &chk.expected_observable_effects {
            check_redacted_scenario_text("check.expected_observable_effects", eff)?;
        }
    }

    let mut seen_case_ids = BTreeSet::new();
    let mut required_cases = Vec::new();
    let mut optional_cases = Vec::new();
    for mut c in input.cases {
        c.case_id = c.case_id.trim().to_string();
        c.fixture_version = c.fixture_version.trim().to_string();
        c.criterion_version = c.criterion_version.trim().to_string();
        c.input_digest = c.input_digest.trim().to_string();
        c.holdout_frozen_digest = trim_non_empty(c.holdout_frozen_digest);
        c.fault_vector = trim_non_empty(c.fault_vector);
        if c.case_id.is_empty()
            || c.fixture_version.is_empty()
            || c.criterion_version.is_empty()
            || c.input_digest.is_empty()
            || c.planned_slots == 0
        {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_MALFORMED: case '{}' requires non-empty case_id, fixture_version, criterion_version, input_digest, and planned_slots >= 1",
                c.case_id
            )));
        }
        if !seen_case_ids.insert(c.case_id.clone()) {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FIXTURE_DUPLICATE_CASE: duplicate case_id '{}'",
                c.case_id
            )));
        }
        check_redacted_scenario_text("case.case_id", &c.case_id)?;
        check_redacted_scenario_text("case.description", &c.description)?;
        if let Some(ref fv) = c.fault_vector {
            check_redacted_scenario_text("case.fault_vector", fv)?;
        }
        if c.partition == EvalCasePartition::Holdout && c.holdout_frozen_digest.is_none() {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_HOLDOUT_NOT_FROZEN: holdout case '{}' must specify holdout_frozen_digest independent of repair",
                c.case_id
            )));
        }
        if c.required {
            required_cases.push(c);
        } else {
            optional_cases.push(c);
        }
    }
    required_cases.sort_by(|a, b| a.case_id.cmp(&b.case_id));
    optional_cases.sort_by(|a, b| a.case_id.cmp(&b.case_id));

    let mut proposal = RegressionScenarioFixtureProposal {
        schema_version: REGRESSION_SCENARIO_FIXTURE_SCHEMA.to_string(),
        proposal_id: input.proposal_id.trim().to_string(),
        proposal_only: true,
        auto_applied: false,
        grants_readiness: false,
        grants_authority: false,
        requires_governance_admission: true,
        source_observation_ref: input.source_observation_ref.trim().to_string(),
        source_trace_hash: input.source_trace_hash.trim().to_string(),
        source_repo: input.source_repo.trim().to_string(),
        source_revision: validated_rev,
        subject_digest: input.subject_digest.trim().to_string(),
        intent_summary: input.intent_summary.trim().to_string(),
        constraints: input.constraints,
        execution_mode: input.execution_mode,
        external_state_mode: input.external_state_mode,
        bounded_inputs: input.bounded_inputs,
        initial_state_digest: input.initial_state_digest.trim().to_string(),
        initial_state_entries: input.initial_state_entries,
        mock_external_tools: input.mock_external_tools,
        deterministic_checks: input.deterministic_checks,
        required_cases,
        optional_cases,
        expected_observable_effects: input.expected_observable_effects,
        policy_hash: input.policy_hash.trim().to_string(),
        compiler_hash: input.compiler_hash.trim().to_string(),
        test_suite_hash: input.test_suite_hash.trim().to_string(),
        replay_fidelity_limits: input.replay_fidelity_limits,
        redacted_omissions: input.redacted_omissions,
        weakness_findings: Vec::new(),
        created_at: time::now_epoch_z(),
        fixture_digest: String::new(),
    };
    proposal.weakness_findings = inspect_fixture_test_weakness(&proposal);
    proposal.fixture_digest = compute_scenario_fixture_digest(&proposal)?;

    let serialized_len = serde_json::to_vec(&proposal)
        .map_err(|e| error::DecapodError::ValidationError(format!("proposal encode failed: {e}")))?
        .len();
    if serialized_len > MAX_SCENARIO_FIXTURE_BYTES {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SIZE_EXCEEDED: serialized fixture proposal ({serialized_len} bytes) exceeds limit ({MAX_SCENARIO_FIXTURE_BYTES} bytes)"
        )));
    }
    Ok(proposal)
}

/// Verify integrity and non-self-authorizing invariants of a serialized [`RegressionScenarioFixtureProposal`].
pub fn verify_scenario_fixture_proposal(
    proposal: &RegressionScenarioFixtureProposal,
) -> Result<(), error::DecapodError> {
    if proposal.schema_version != REGRESSION_SCENARIO_FIXTURE_SCHEMA {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_SCHEMA_MISMATCH: expected '{REGRESSION_SCENARIO_FIXTURE_SCHEMA}', got '{}'",
            proposal.schema_version
        )));
    }
    if !proposal.proposal_only
        || proposal.auto_applied
        || proposal.grants_readiness
        || proposal.grants_authority
        || !proposal.requires_governance_admission
    {
        return Err(error::DecapodError::ValidationError(
            "EVAL_FIXTURE_PROPOSAL_ONLY_VIOLATION: scenario fixture proposal must remain proposal_only=true, auto_applied=false, grants_readiness=false, grants_authority=false, requires_governance_admission=true".to_string(),
        ));
    }
    let expected = compute_scenario_fixture_digest(proposal)?;
    if expected != proposal.fixture_digest {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_TAMPERED: fixture_digest '{}' != computed '{expected}'",
            proposal.fixture_digest
        )));
    }
    Ok(())
}

/// Convert an admitted, weakness-free [`RegressionScenarioFixtureProposal`] into [`RequiredEvalCase`] entries
/// ready for `decapod qa eval plan --required-cases-file` (#2696).
pub fn proposal_to_required_eval_cases(
    proposal: &RegressionScenarioFixtureProposal,
) -> Result<Vec<RequiredEvalCase>, error::DecapodError> {
    verify_scenario_fixture_proposal(proposal)?;
    let findings = inspect_fixture_test_weakness(proposal);
    let blocking: Vec<String> = findings
        .iter()
        .filter(|f| f.blocking)
        .map(|f| format!("{}({}): {}", f.code, f.target, f.detail))
        .collect();
    if !blocking.is_empty() {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FIXTURE_WEAKNESS_BLOCKED: cannot admit weak or self-serving scenario fixture: {}",
            blocking.join(" | ")
        )));
    }
    let mut out: Vec<RequiredEvalCase> = proposal
        .required_cases
        .iter()
        .map(|c| RequiredEvalCase {
            case_id: c.case_id.clone(),
            fixture_version: c.fixture_version.clone(),
            criterion_version: c.criterion_version.clone(),
            input_digest: c.input_digest.clone(),
            planned_slots: c.planned_slots,
            independent_criterion: true,
            partition: Some(c.partition),
            holdout_frozen_digest: c.holdout_frozen_digest.clone(),
            policy_hash: Some(proposal.policy_hash.clone()),
            compiler_hash: Some(proposal.compiler_hash.clone()),
            test_suite_hash: Some(proposal.test_suite_hash.clone()),
            require_failing_baseline: Some(c.partition == EvalCasePartition::Regression),
        })
        .collect();
    out.sort_by(|a, b| a.case_id.cmp(&b.case_id));
    Ok(out)
}

/// Record a versioned, strictly advisory model judgment bound to an exact run observation (#2696).
/// NEVER mints independent proof, NEVER overrides deterministic failure, and NEVER alters `verdict_ref`.
#[allow(clippy::too_many_arguments)]
pub fn record_advisory_judgment(
    store: &Store,
    plan_id: &str,
    run_id: &str,
    judge_model_id: &str,
    judge_prompt_hash: &str,
    judge_rubric_version: &str,
    verdict: AdvisoryVerdictLabel,
    explanation: &str,
    failure_reason: Option<String>,
) -> Result<(AdvisoryModelJudgment, bool), error::DecapodError> {
    let plan = load_plan(store, plan_id)?;
    let mut run = load_run(store, run_id)?;
    if run.plan_id != plan.plan_id {
        return Err(error::DecapodError::ValidationError(format!(
            "run '{}' belongs to plan '{}', not '{}'",
            run_id, run.plan_id, plan.plan_id
        )));
    }
    if judge_model_id.trim().is_empty()
        || judge_prompt_hash.trim().is_empty()
        || judge_rubric_version.trim().is_empty()
        || explanation.trim().is_empty()
    {
        return Err(error::DecapodError::ValidationError(
            "EVAL_ADVISORY_JUDGMENT_INVALID: judge_model_id, judge_prompt_hash, judge_rubric_version, and explanation must be non-empty".to_string(),
        ));
    }
    if !verify_trace_for_run(&run) {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_EVIDENCE_UNAVAILABLE: trace bundle for run '{}' is missing or failed integrity verification",
            run_id
        )));
    }
    let current_obs_digest = effective_observation_digest(&run)?;
    if run.observation_digest.is_empty() {
        run.observation_digest = current_obs_digest.clone();
    }

    let disagreement =
        classify_deterministic_disagreement(verdict, run.deterministic_criterion_passed);
    let judgment_hash = hash_json(&serde_json::json!({
        "plan_id": plan.plan_id,
        "run_id": run.run_id,
        "observation_digest": current_obs_digest,
        "trace_hash": run.trace_hash,
        "judge_model_id": judge_model_id.trim(),
        "judge_prompt_hash": judge_prompt_hash.trim(),
        "judge_rubric_version": judge_rubric_version.trim(),
        "verdict": verdict,
        "explanation": explanation.trim(),
        "failure_reason": failure_reason,
        "deterministic_criterion_passed": run.deterministic_criterion_passed,
        "disagreement": disagreement,
        "advisory_only": true,
        "grants_independent_proof": false,
        "authorizes_promotion": false,
    }))?;

    if let Some(existing) = run
        .advisory_judgments
        .iter()
        .find(|j| j.judgment_hash == judgment_hash)
    {
        return Ok((existing.clone(), true));
    }

    let judgment = AdvisoryModelJudgment {
        judgment_id: format!("ADV_{}_{}", run_id, judgment_hash[..10].to_uppercase()),
        plan_id: plan.plan_id,
        run_id: run.run_id.clone(),
        observation_digest: current_obs_digest,
        trace_hash: run.trace_hash.clone(),
        judge_model_id: judge_model_id.trim().to_string(),
        judge_prompt_hash: judge_prompt_hash.trim().to_string(),
        judge_rubric_version: judge_rubric_version.trim().to_string(),
        verdict,
        explanation: explanation.trim().to_string(),
        failure_reason,
        deterministic_criterion_passed: run.deterministic_criterion_passed,
        disagreement,
        advisory_only: true,
        grants_independent_proof: false,
        authorizes_promotion: false,
        recorded_at: time::now_epoch_z(),
        judgment_hash,
    };

    run.advisory_judgments.push(judgment.clone());
    run.run_hash = String::new();
    run.run_hash = hash_json(&serde_json::to_value(&run).unwrap())?;
    write_json(eval_run_path(store, &run.run_id), &run)?;
    Ok((judgment, false))
}

/// Summarize versioned advisory model grader disagreement, unknown outcomes, and sensitivity
/// to judge model/prompt changes across exact observation bindings (#2696).
pub fn summarize_advisory_sensitivity(
    judgments: &[AdvisoryModelJudgment],
) -> AdvisoryGraderSensitivitySummary {
    let mut total_advisory_judgments = 0u32;
    let mut unknown_judgments = 0u32;
    let mut disagreements_with_deterministic = 0u32;
    let mut judge_false_positives = 0u32;
    let mut judge_false_negatives = 0u32;

    let mut by_run_obs: BTreeMap<(&str, &str), Vec<&AdvisoryModelJudgment>> = BTreeMap::new();
    for j in judgments {
        total_advisory_judgments += 1;
        if j.verdict == AdvisoryVerdictLabel::Unknown {
            unknown_judgments += 1;
        }
        match j.disagreement {
            DeterministicDisagreementKind::JudgeFalsePositiveOverDeterministicFail => {
                disagreements_with_deterministic += 1;
                judge_false_positives += 1;
            }
            DeterministicDisagreementKind::JudgeFalseNegativeOverDeterministicPass => {
                disagreements_with_deterministic += 1;
                judge_false_negatives += 1;
            }
            _ => {}
        }
        by_run_obs
            .entry((j.run_id.as_str(), j.observation_digest.as_str()))
            .or_default()
            .push(j);
    }

    let mut cross_grader_disagreement_runs = BTreeSet::new();
    let mut judge_model_sensitive_runs = BTreeSet::new();
    let mut judge_prompt_sensitive_runs = BTreeSet::new();

    for ((run_id, _obs), group) in by_run_obs {
        let distinct_verdicts: BTreeSet<AdvisoryVerdictLabel> =
            group.iter().map(|j| j.verdict).collect();
        if distinct_verdicts.len() > 1 {
            cross_grader_disagreement_runs.insert(run_id.to_string());
        }
        for i in 0..group.len() {
            for k in (i + 1)..group.len() {
                let a = group[i];
                let b = group[k];
                if a.verdict != b.verdict {
                    if a.judge_model_id != b.judge_model_id
                        && a.judge_prompt_hash == b.judge_prompt_hash
                    {
                        judge_model_sensitive_runs.insert(run_id.to_string());
                    }
                    if a.judge_prompt_hash != b.judge_prompt_hash
                        && a.judge_model_id == b.judge_model_id
                    {
                        judge_prompt_sensitive_runs.insert(run_id.to_string());
                    }
                }
            }
        }
    }

    AdvisoryGraderSensitivitySummary {
        total_advisory_judgments,
        unknown_judgments,
        disagreements_with_deterministic,
        judge_false_positives_over_deterministic_fail: judge_false_positives,
        judge_false_negatives_over_deterministic_pass: judge_false_negatives,
        cross_grader_disagreement_runs: cross_grader_disagreement_runs.into_iter().collect(),
        judge_model_sensitive_runs: judge_model_sensitive_runs.into_iter().collect(),
        judge_prompt_sensitive_runs: judge_prompt_sensitive_runs.into_iter().collect(),
        grants_independent_proof: false,
        authorizes_promotion: false,
    }
}

fn build_advisory_sensitivity_for_runs(
    runs: &[&EvalRun],
) -> Option<AdvisoryGraderSensitivitySummary> {
    let mut active_judgments = Vec::new();
    for run in runs {
        let current_obs = effective_observation_digest(run).unwrap_or_default();
        for j in &run.advisory_judgments {
            if j.observation_digest == current_obs {
                active_judgments.push(j.clone());
            }
        }
    }
    if active_judgments.is_empty() {
        return None;
    }
    Some(summarize_advisory_sensitivity(&active_judgments))
}

fn build_execution_mode_summary(
    plan: &EvalPlan,
    runs: &[&EvalRun],
) -> Option<ExecutionModeSummary> {
    let any_run_mode = runs
        .iter()
        .any(|r| r.execution_mode.is_some() || r.external_state_mode.is_some());
    if plan.execution_mode.is_none() && plan.replay_fidelity_limits.is_empty() && !any_run_mode {
        return None;
    }

    let superseded: BTreeSet<&str> = runs
        .iter()
        .filter_map(|r| r.supersedes_run_id.as_deref())
        .collect();
    let active: Vec<&&EvalRun> = runs
        .iter()
        .filter(|r| !superseded.contains(r.run_id.as_str()))
        .collect();

    let mut det = 0u32;
    let mut live = 0u32;
    let mut repeated = 0u32;
    let mut unknown = 0u32;
    let mut unspecified = 0u32;
    let mut mocked_ext = 0u32;
    let mut live_ext = 0u32;
    let mut unknown_ext = 0u32;

    for run in &active {
        match run.execution_mode {
            Some(EvalExecutionMode::DeterministicOfflineReplay) => det += 1,
            Some(EvalExecutionMode::NondeterministicLiveRerun) => live += 1,
            Some(EvalExecutionMode::RepeatedRun) => repeated += 1,
            Some(EvalExecutionMode::UnknownExternalState) => unknown += 1,
            None => unspecified += 1,
        }
        match run.external_state_mode {
            Some(ExternalStateMode::MockedDeterministic) => mocked_ext += 1,
            Some(ExternalStateMode::LiveExternal) => live_ext += 1,
            Some(ExternalStateMode::UnknownExternal) => unknown_ext += 1,
            None => {}
        }
    }

    let claims_offline_determinism = !active.is_empty()
        && det == active.len() as u32
        && mocked_ext == active.len() as u32
        && live == 0
        && repeated == 0
        && unknown == 0
        && live_ext == 0
        && unknown_ext == 0;

    Some(ExecutionModeSummary {
        plan_execution_mode: plan.execution_mode,
        deterministic_offline_replay_runs: det,
        nondeterministic_live_rerun_runs: live,
        repeated_runs: repeated,
        unknown_external_state_runs: unknown,
        unspecified_mode_runs: unspecified,
        mocked_external_state_runs: mocked_ext,
        live_external_state_runs: live_ext,
        unknown_external_state_mode_runs: unknown_ext,
        claims_offline_determinism,
        replay_fidelity_limits: plan.replay_fidelity_limits.clone(),
    })
}

fn build_plan_subject_binding(plan: &EvalPlan) -> Option<EvalSubjectBinding> {
    if plan.subject_repo.is_none()
        && plan.baseline_revision.is_none()
        && plan.candidate_revision.is_none()
        && plan.baseline_subject_digest.is_none()
        && plan.candidate_subject_digest.is_none()
        && plan.policy_hash.is_none()
        && plan.compiler_hash.is_none()
        && plan.test_suite_hash.is_none()
    {
        return None;
    }
    Some(EvalSubjectBinding {
        subject_repo: plan.subject_repo.clone(),
        baseline_revision: plan.baseline_revision.clone(),
        candidate_revision: plan.candidate_revision.clone(),
        baseline_subject_digest: plan.baseline_subject_digest.clone(),
        candidate_subject_digest: plan.candidate_subject_digest.clone(),
        policy_hash: plan.policy_hash.clone(),
        compiler_hash: plan.compiler_hash.clone(),
        test_suite_hash: plan.test_suite_hash.clone(),
    })
}

/// Current repository/revision/subject/contract coordinates checked fail-closed against stored
/// regression fixture proof (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CurrentRegressionSubject {
    pub repo: String,
    pub baseline_revision: String,
    pub candidate_revision: String,
    pub baseline_subject_digest: String,
    pub candidate_subject_digest: String,
    pub input_digest_by_case: BTreeMap<String, String>,
    pub policy_hash: String,
    pub compiler_hash: String,
    pub test_suite_hash: String,
    pub expected_holdout_digests: BTreeMap<String, String>,
    pub require_offline_deterministic_replay: bool,
}

/// Independently checked regression proof verdict bound to exact `(repo, revision, subject_digest)`
/// and exact `(input, test, policy, compiler)` hashes (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegressionProofVerdict {
    pub schema_version: String,
    pub aggregate_id: String,
    pub plan_id: String,
    pub verified: bool,
    pub baseline_reproduced_failure: bool,
    pub candidate_passed_independent_checks: bool,
    pub holdout_isolation_preserved: bool,
    pub execution_mode_honest: bool,
    pub claims_offline_determinism: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_grader_sensitivity: Option<AdvisoryGraderSensitivitySummary>,
    pub invalidation_reasons: Vec<String>,
    pub replay_fidelity_limits: Vec<String>,
    pub typed_evidence_digest: String,
}

/// Verify an exact-subject regression fixture proof from stored eval artifacts (#2696).
///
/// Enforces fail-closed:
/// 1. Live store gate recheck (`evaluate_gate_decision_with_store`) passes with zero tampering.
/// 2. Exact `(repo, baseline_revision, candidate_revision, baseline_subject_digest, candidate_subject_digest)` binding
///    with distinct baseline vs candidate subject.
/// 3. Exact `(input_digest, test_suite_hash, policy_hash, compiler_hash)` binding — any change invalidates proof.
/// 4. Frozen holdout isolation — no expected frozen holdout case may be dropped or mutated.
/// 5. Failing baseline + passing candidate against independent deterministic checks (model graders stay strictly advisory).
/// 6. Explicit execution mode honesty — live reruns or unknown external state cannot claim offline determinism.
pub fn verify_regression_fixture_proof(
    store_root: &Path,
    aggregate_id: &str,
    min_runs: u32,
    max_regression: f64,
    current: &CurrentRegressionSubject,
) -> Result<RegressionProofVerdict, error::DecapodError> {
    let agg = load_aggregate_from_store_root(store_root, aggregate_id)?;
    let plan = load_plan_from_store_root(store_root, &agg.plan_id)?;
    let runs = load_all_runs_for_plan_from_store_root(store_root, &plan.plan_id)?;

    let mut reasons = Vec::new();
    let (gate_pass, mut gate_reasons) =
        evaluate_gate_decision_with_store(store_root, &agg, min_runs, max_regression)?;
    if !gate_pass {
        reasons.append(&mut gate_reasons);
    }

    // 1. Exact (repo, revision, subject_digest) binding + baseline != candidate repair check.
    if current.baseline_revision == current.candidate_revision
        && current.baseline_subject_digest == current.candidate_subject_digest
    {
        reasons.push(
            "EVAL_PROOF_INVALIDATED_IDENTICAL_SUBJECT: baseline and candidate share identical revision and subject_digest"
                .to_string(),
        );
    }
    if plan.subject_repo.as_deref() != Some(current.repo.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_REPO_CHANGED: plan subject_repo {:?} != current '{}'",
            plan.subject_repo, current.repo
        ));
    }
    if plan.baseline_revision.as_deref() != Some(current.baseline_revision.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_REVISION_CHANGED: plan baseline_revision {:?} != current '{}'",
            plan.baseline_revision, current.baseline_revision
        ));
    }
    if plan.candidate_revision.as_deref() != Some(current.candidate_revision.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_REVISION_CHANGED: plan candidate_revision {:?} != current '{}'",
            plan.candidate_revision, current.candidate_revision
        ));
    }
    if plan.baseline_subject_digest.as_deref() != Some(current.baseline_subject_digest.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_SUBJECT_CHANGED: plan baseline_subject_digest {:?} != current '{}'",
            plan.baseline_subject_digest, current.baseline_subject_digest
        ));
    }
    if plan.candidate_subject_digest.as_deref() != Some(current.candidate_subject_digest.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_SUBJECT_CHANGED: plan candidate_subject_digest {:?} != current '{}'",
            plan.candidate_subject_digest, current.candidate_subject_digest
        ));
    }

    // 2. Exact policy / compiler / test-suite hash invalidation.
    if plan.policy_hash.as_deref() != Some(current.policy_hash.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_POLICY_CHANGED: plan policy_hash {:?} != current '{}'",
            plan.policy_hash, current.policy_hash
        ));
    }
    if plan.compiler_hash.as_deref() != Some(current.compiler_hash.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_COMPILER_CHANGED: plan compiler_hash {:?} != current '{}'",
            plan.compiler_hash, current.compiler_hash
        ));
    }
    if plan.test_suite_hash.as_deref() != Some(current.test_suite_hash.as_str()) {
        reasons.push(format!(
            "EVAL_PROOF_INVALIDATED_TEST_CHANGED: plan test_suite_hash {:?} != current '{}'",
            plan.test_suite_hash, current.test_suite_hash
        ));
    }

    // 3. Per-case input digest invalidation & frozen holdout isolation.
    let mut holdout_isolation_preserved = true;
    for (case_id, expected_input) in &current.input_digest_by_case {
        match plan.required_cases.iter().find(|c| &c.case_id == case_id) {
            None => {
                reasons.push(format!(
                    "EVAL_PROOF_INVALIDATED_INPUT_CHANGED: expected required case '{}' missing from plan '{}'",
                    case_id, plan.plan_id
                ));
            }
            Some(c) if &c.input_digest != expected_input => {
                reasons.push(format!(
                    "EVAL_PROOF_INVALIDATED_INPUT_CHANGED: case '{}' input_digest '{}' != current '{}'",
                    case_id, c.input_digest, expected_input
                ));
            }
            Some(_) => {}
        }
    }
    for (holdout_id, expected_digest) in &current.expected_holdout_digests {
        match plan
            .required_cases
            .iter()
            .find(|c| &c.case_id == holdout_id && c.partition == Some(EvalCasePartition::Holdout))
        {
            None => {
                holdout_isolation_preserved = false;
                reasons.push(format!(
                    "EVAL_HOLDOUT_ISOLATION_VIOLATION: frozen holdout case '{}' was dropped or reclassified in plan '{}'",
                    holdout_id, plan.plan_id
                ));
            }
            Some(c) if c.holdout_frozen_digest.as_deref() != Some(expected_digest.as_str()) => {
                holdout_isolation_preserved = false;
                reasons.push(format!(
                    "EVAL_HOLDOUT_ISOLATION_VIOLATION: frozen holdout case '{}' digest {:?} != expected '{}'",
                    holdout_id, c.holdout_frozen_digest, expected_digest
                ));
            }
            Some(_) => {}
        }
    }

    // 4. Failing baseline + passing candidate against independent deterministic checks.
    let scoped_runs: Vec<&EvalRun> = runs
        .iter()
        .filter(|r| {
            r.plan_id == plan.plan_id
                && (r.variant == agg.baseline_variant || r.variant == agg.candidate_variant)
        })
        .collect();
    let req_evals = evaluate_required_cases(
        store_root,
        &plan,
        &runs,
        &agg.baseline_variant,
        &agg.candidate_variant,
    );
    let mut baseline_reproduced_failure = false;
    let mut candidate_passed_independent_checks = !req_evals.is_empty();
    for eval_case in &req_evals {
        if !eval_case.passed || !eval_case.independent_criterion {
            candidate_passed_independent_checks = false;
            if eval_case.partition == Some(EvalCasePartition::Holdout) {
                holdout_isolation_preserved = false;
            }
        }
        if eval_case.partition == Some(EvalCasePartition::Regression) {
            let baseline_det_failed = scoped_runs.iter().any(|r| {
                r.variant == agg.baseline_variant
                    && r.task_ref == eval_case.case_id
                    && r.deterministic_criterion_passed == Some(false)
            });
            let candidate_det_passed = scoped_runs.iter().any(|r| {
                r.variant == agg.candidate_variant
                    && r.task_ref == eval_case.case_id
                    && r.deterministic_criterion_passed == Some(true)
            });
            if baseline_det_failed && candidate_det_passed && eval_case.decision == "fixed" {
                baseline_reproduced_failure = true;
            }
        }
    }
    if !baseline_reproduced_failure {
        reasons.push(
            "EVAL_REGRESSION_BASELINE_DID_NOT_FAIL: no required regression case reproduced an independent deterministic baseline failure followed by a passing candidate"
                .to_string(),
        );
    }
    if !candidate_passed_independent_checks {
        reasons.push(
            "EVAL_CANDIDATE_INDEPENDENT_CHECKS_FAILED: one or more required regression, adversarial, or holdout cases failed independent deterministic checks"
                .to_string(),
        );
    }

    // 5. Execution mode honesty & replay limits.
    let mode_summary = build_execution_mode_summary(&plan, &scoped_runs);
    let claims_offline_determinism = mode_summary
        .as_ref()
        .is_some_and(|s| s.claims_offline_determinism);
    let execution_mode_honest =
        !current.require_offline_deterministic_replay || claims_offline_determinism;
    if !execution_mode_honest {
        reasons.push(
            "EVAL_OFFLINE_REPLAY_REQUIRED: current proof policy requires deterministic_offline_replay with mocked external state; live rerun or unknown external state cannot claim offline determinism"
                .to_string(),
        );
    }

    // 6. Advisory model grader sensitivity (strictly non-authoritative).
    let advisory_grader_sensitivity = build_advisory_sensitivity_for_runs(&scoped_runs);
    let verified = reasons.is_empty()
        && baseline_reproduced_failure
        && candidate_passed_independent_checks
        && holdout_isolation_preserved
        && execution_mode_honest;

    let mut verdict = RegressionProofVerdict {
        schema_version: REGRESSION_PROOF_SCHEMA.to_string(),
        aggregate_id: agg.aggregate_id,
        plan_id: plan.plan_id,
        verified,
        baseline_reproduced_failure,
        candidate_passed_independent_checks,
        holdout_isolation_preserved,
        execution_mode_honest,
        claims_offline_determinism,
        advisory_grader_sensitivity,
        invalidation_reasons: reasons,
        replay_fidelity_limits: plan.replay_fidelity_limits,
        typed_evidence_digest: String::new(),
    };
    verdict.typed_evidence_digest = hash_json(&serde_json::to_value(&verdict).unwrap())?;
    Ok(verdict)
}

// ---------------------------------------------------------------------------
// #2696 Failure Families and Exact Occurrence Preservation
// (Coordinating #2476, #2589, and Memoria authorized recall)
// ---------------------------------------------------------------------------

pub const FAILURE_FAMILY_INDEX_SCHEMA: &str = "decapod.eval-failure-family-index.v1";
pub const FAILURE_SIGNATURE_NORMALIZER_V1: &str = "sig-norm.v1";
pub const FAILURE_SIGNATURE_NORMALIZER_V2: &str = "sig-norm.v2";
pub const MAX_FAILURE_OBSERVATIONS: usize = 256;
pub const MAX_FAMILY_SOURCE_REFS: usize = 64;

/// Origin class of a bounded redacted failure observation (#2696).
/// `MemoriaRecall` is strictly advisory-only and can never confer authority or close obligations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureObservationSourceKind {
    EvalRun,
    VerificationCheck,
    IncidentBundle,
    PortableObservation,
    MemoriaRecall,
}

/// Coverage completeness of a redacted failure observation (#2696, #2476).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCoverageStatus {
    Complete,
    Partial,
    Truncated,
    Unknown,
}

/// Identity provenance status of a preserved failure occurrence (#2696, #2476).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OccurrenceIdentityStatus {
    StableIdentity,
    MissingStableIdentity,
    ConflictingIdentity,
}

/// Disposition of an individual preserved failure occurrence (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureOccurrenceDisposition {
    Unresolved,
    Investigating,
    QualifiedRepairRecorded,
    RecurredAfterQualifiedRepair,
    ConflictUnresolved,
}

impl FailureOccurrenceDisposition {
    pub const fn is_unresolved(self) -> bool {
        !matches!(self, Self::QualifiedRepairRecorded)
    }
}

/// Aggregate obligation disposition of a failure family (#2696).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FamilyObligationStatus {
    Unresolved,
    QualifiedRepairRecorded,
    ReopenedByRecurrence,
    ConflictedUnresolved,
}

/// Applicable subject coordinates attached to a failure observation (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct FailureApplicableSubject {
    pub repo: String,
    pub obligation_id: String,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_digest: Option<String>,
}

/// Canonical grouping key for an applicable subject (stable across baseline/repair/post-repair revisions).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FailureApplicableSubjectKey {
    pub repo: String,
    pub obligation_id: String,
    pub scope: String,
}

impl FailureApplicableSubject {
    pub fn grouping_key(&self) -> FailureApplicableSubjectKey {
        FailureApplicableSubjectKey {
            repo: self.repo.clone(),
            obligation_id: self.obligation_id.clone(),
            scope: self.scope.clone(),
        }
    }
}

/// Comparable, bounded, redacted failure observation referencing an existing failure, incident,
/// verification, or authorized Memoria recall source rather than raw transcripts (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RedactedFailureObservation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    pub source_ref: String,
    pub source_kind: FailureObservationSourceKind,
    pub coverage_status: FailureCoverageStatus,
    pub verified_predicate: String,
    pub applicable_subject: FailureApplicableSubject,
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_digest: Option<String>,
    pub output_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub redacted_message_summary: String,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspected_cause_tag: Option<String>,
    #[serde(default = "default_occurrence_disposition")]
    pub disposition: FailureOccurrenceDisposition,
}

const fn default_occurrence_disposition() -> FailureOccurrenceDisposition {
    FailureOccurrenceDisposition::Unresolved
}

/// Typed classification correction that reclassifies an observed failure without erasing its
/// original classification history or discharging an earlier obligation (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FailureClassificationCorrection {
    pub correction_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_delivery_identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_source_ref: Option<String>,
    pub corrected_by: String,
    pub corrected_at: String,
    pub reason: String,
    pub new_verified_predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_signature_version: Option<String>,
}

/// Independently verified repair record bound to exact predicate and subject (#2696).
/// Unverified records (`verified_independently = false`) are ignored and cannot mark repair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct QualifiedRepairRecord {
    pub repair_id: String,
    pub verified_predicate: String,
    pub applicable_subject: FailureApplicableSubjectKey,
    pub repair_revision: String,
    pub repair_subject_digest: String,
    pub repair_proof_digest: String,
    pub verified_at: String,
    pub verified_independently: bool,
}

/// Subsequent tool/check call observation evaluated to verify that a later successful unrelated call
/// (even with the same `tool_name` or output text) cannot close an earlier failure obligation (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RelatedCallObservation {
    pub call_id: String,
    pub tool_name: String,
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_predicate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_digest: Option<String>,
    pub succeeded: bool,
    pub observed_at: String,
}

/// Pure input bundle for deterministic failure-family grouping (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FailureFamilyGroupingInput {
    #[serde(default = "default_failure_signature_version")]
    pub signature_version: String,
    #[serde(default)]
    pub observations: Vec<RedactedFailureObservation>,
    #[serde(default)]
    pub classification_corrections: Vec<FailureClassificationCorrection>,
    #[serde(default)]
    pub qualified_repairs: Vec<QualifiedRepairRecord>,
    #[serde(default)]
    pub related_calls: Vec<RelatedCallObservation>,
    #[serde(default)]
    pub truncated_input: bool,
}

fn default_failure_signature_version() -> String {
    FAILURE_SIGNATURE_NORMALIZER_V1.to_string()
}

/// Versioned normalized failure signature used strictly as an investigation index, never as an
/// assertion of common root cause (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NormalizedFailureSignature {
    pub signature_version: String,
    pub verified_predicate: String,
    pub normalized_failure_class: String,
    pub normalized_message_template: String,
    pub signature: String,
    pub signature_role: String,
    pub common_root_cause_asserted: bool,
}

/// Immutable audit record of a classification correction applied to a failure observation (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClassificationRevisionEntry {
    pub correction_id: String,
    pub corrected_by: String,
    pub corrected_at: String,
    pub reason: String,
    pub original_verified_predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_error_code: Option<String>,
    pub original_signature_version: String,
    pub original_signature: String,
    pub new_verified_predicate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_error_code: Option<String>,
    pub new_signature_version: String,
    pub new_signature: String,
}

/// Surfaced identity conflict when two deliveries share one `delivery_identity` with diverging
/// payloads (never silently collapsed via last-write-wins, #2476/#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct FailureIdentityConflict {
    pub delivery_identity: String,
    pub family_ids: Vec<String>,
    pub conflicting_payload_digests: Vec<String>,
    pub source_refs: Vec<String>,
    pub detail: String,
}

/// Exact preserved distinct failure occurrence inside a [`FailureFamily`] (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PreservedFailureOccurrence {
    pub occurrence_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_identity: Option<String>,
    pub identity_status: OccurrenceIdentityStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt_id: Option<String>,
    pub source_ref: String,
    pub source_kind: FailureObservationSourceKind,
    pub advisory_only: bool,
    pub coverage_status: FailureCoverageStatus,
    pub verified_predicate: String,
    pub applicable_subject: FailureApplicableSubject,
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_digest: Option<String>,
    pub output_digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    pub redacted_message_summary: String,
    pub normalized_message_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspected_cause_tag: Option<String>,
    pub first_observed_at: String,
    pub last_observed_at: String,
    pub delivery_count: u32,
    pub disposition: FailureOccurrenceDisposition,
    pub classification_corrected: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classification_history: Vec<ClassificationRevisionEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_repair_id: Option<String>,
    pub event_payload_digest: String,
}

/// Deterministic failure-family investigation index grouping comparable redacted observations by
/// `(verified_predicate, applicable_subject, signature_version, normalized_failure_signature)`
/// while preserving every distinct occurrence, attempt, input, source/coverage, and unresolved
/// disposition (#2696).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailureFamily {
    pub family_id: String,
    pub verified_predicate: String,
    pub applicable_subject: FailureApplicableSubjectKey,
    pub signature_version: String,
    pub normalized_failure_signature: String,
    pub normalized_failure_class: String,
    pub signature_role: String,
    pub common_root_cause_asserted: bool,
    pub grants_readiness: bool,
    pub grants_authority: bool,
    pub distinct_occurrence_count: u32,
    pub total_delivered_events: u32,
    pub duplicate_deliveries_collapsed: u32,
    pub missing_identity_count: u32,
    pub identity_conflict_count: u32,
    pub distinct_attempt_count_exact: bool,
    pub distinct_attempt_ids: Vec<String>,
    pub distinct_input_digests: Vec<String>,
    pub unknown_input_count: u32,
    pub changed_inputs_detected: bool,
    pub distinct_output_digests: Vec<String>,
    pub distinct_revisions: Vec<String>,
    pub distinct_suspected_causes: Vec<String>,
    pub first_observed_at: String,
    pub last_observed_at: String,
    pub source_refs: Vec<String>,
    pub source_kinds: Vec<FailureObservationSourceKind>,
    pub coverage_statuses: Vec<FailureCoverageStatus>,
    pub coverage_complete: bool,
    pub unresolved_disposition_count: u32,
    pub obligation_status: FamilyObligationStatus,
    pub recurred_after_qualified_repair: bool,
    pub recurrence_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prior_qualified_repairs: Vec<QualifiedRepairRecord>,
    pub unrelated_success_ignored_count: u32,
    pub occurrences: Vec<PreservedFailureOccurrence>,
}

/// Complete deterministic failure-family investigation index over bounded redacted observations
/// (#2696). Never asserts common root cause, never grants readiness/authority, never closes
/// obligations, and never collects raw transcripts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FailureFamilyIndex {
    pub schema_version: String,
    pub signature_version: String,
    pub signature_role: String,
    pub common_root_cause_asserted: bool,
    pub grants_readiness: bool,
    pub grants_authority: bool,
    pub closes_earlier_obligations: bool,
    pub raw_transcripts_collected: bool,
    pub total_input_observations: u32,
    pub total_distinct_occurrences: u32,
    pub duplicate_deliveries_collapsed: u32,
    pub missing_identity_observations: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity_conflicts: Vec<FailureIdentityConflict>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classification_corrections_applied: Vec<ClassificationRevisionEntry>,
    pub unrelated_successful_calls_ignored: u32,
    pub truncated_input: bool,
    pub families: Vec<FailureFamily>,
    pub index_digest: String,
}

fn normalize_volatile_failure_message(raw: &str) -> String {
    let mut normalized_tokens = Vec::new();
    for token in raw.split_whitespace() {
        let trimmed = token.trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '[' | ']'));
        let lower = trimmed.to_ascii_lowercase();
        let replacement = if lower.starts_with("sha256:")
            || (trimmed.len() >= 16 && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        {
            "<hex>"
        } else if trimmed.len() >= 19
            && trimmed.as_bytes().get(4) == Some(&b'-')
            && trimmed.as_bytes().get(7) == Some(&b'-')
            && (trimmed.contains('T') || trimmed.contains('t'))
        {
            "<ts>"
        } else if trimmed.starts_with('/') && trimmed.len() > 1 {
            "<path>"
        } else if let Some((k, v)) = trimmed.split_once('=') {
            if v.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
                && v.chars().any(|c| c.is_ascii_digit())
            {
                let key_lc = k.to_ascii_lowercase();
                normalized_tokens.push(format!("{key_lc}=<val>"));
                continue;
            }
            trimmed
        } else if trimmed
            .trim_end_matches("ms")
            .trim_end_matches('s')
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
            && trimmed.chars().any(|c| c.is_ascii_digit())
        {
            "<num>"
        } else {
            trimmed
        };
        if !replacement.is_empty() {
            normalized_tokens.push(replacement.to_ascii_lowercase());
        }
    }
    normalized_tokens.join(" ")
}

/// Compute a deterministic, versioned normalized failure signature strictly for investigation
/// indexing (never an assertion of common root cause, #2696).
pub fn normalize_failure_signature(
    signature_version: &str,
    verified_predicate: &str,
    error_code: Option<&str>,
    redacted_message_summary: &str,
) -> Result<NormalizedFailureSignature, error::DecapodError> {
    let version = signature_version.trim();
    if !matches!(
        version,
        FAILURE_SIGNATURE_NORMALIZER_V1 | FAILURE_SIGNATURE_NORMALIZER_V2
    ) {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FAILURE_SIGNATURE_VERSION_UNSUPPORTED: unsupported signature normalizer version '{version}'"
        )));
    }
    let pred = verified_predicate.trim();
    if pred.is_empty() {
        return Err(error::DecapodError::ValidationError(
            "EVAL_FAILURE_OBSERVATION_INVALID: verified_predicate must be non-empty".to_string(),
        ));
    }
    check_redacted_scenario_text("verified_predicate", pred)?;
    check_redacted_scenario_text("redacted_message_summary", redacted_message_summary)?;
    if let Some(code) = error_code {
        check_redacted_scenario_text("error_code", code)?;
    }

    let normalized_message_template = normalize_volatile_failure_message(redacted_message_summary);
    let normalized_failure_class = error_code
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| classify_failure(redacted_message_summary));

    let payload = match version {
        FAILURE_SIGNATURE_NORMALIZER_V1 => serde_json::json!({
            "signature_version": version,
            "verified_predicate": pred,
            "normalized_failure_class": normalized_failure_class,
        }),
        FAILURE_SIGNATURE_NORMALIZER_V2 => serde_json::json!({
            "signature_version": version,
            "verified_predicate": pred,
            "normalized_failure_class": normalized_failure_class,
            "normalized_message_template": normalized_message_template,
        }),
        _ => unreachable!(),
    };
    let digest = hash_json(&payload)?;

    Ok(NormalizedFailureSignature {
        signature_version: version.to_string(),
        verified_predicate: pred.to_string(),
        normalized_failure_class,
        normalized_message_template,
        signature: format!("sha256:{digest}"),
        signature_role: "investigation_index_only".to_string(),
        common_root_cause_asserted: false,
    })
}

fn validate_redacted_failure_observation(
    idx: usize,
    obs: &RedactedFailureObservation,
) -> Result<(), error::DecapodError> {
    for (field, val) in [
        ("source_ref", obs.source_ref.as_str()),
        ("verified_predicate", obs.verified_predicate.as_str()),
        (
            "applicable_subject.repo",
            obs.applicable_subject.repo.as_str(),
        ),
        (
            "applicable_subject.obligation_id",
            obs.applicable_subject.obligation_id.as_str(),
        ),
        (
            "applicable_subject.scope",
            obs.applicable_subject.scope.as_str(),
        ),
        ("tool_name", obs.tool_name.as_str()),
        ("output_digest", obs.output_digest.as_str()),
        (
            "redacted_message_summary",
            obs.redacted_message_summary.as_str(),
        ),
        ("observed_at", obs.observed_at.as_str()),
    ] {
        if val.trim().is_empty() {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FAILURE_OBSERVATION_INVALID: observations[{idx}].{field} must be non-empty"
            )));
        }
        check_redacted_scenario_text(&format!("observations[{idx}].{field}"), val)?;
    }
    for (field, opt) in [
        ("delivery_identity", obs.delivery_identity.as_deref()),
        ("attempt_id", obs.attempt_id.as_deref()),
        ("input_digest", obs.input_digest.as_deref()),
        ("error_code", obs.error_code.as_deref()),
        ("suspected_cause_tag", obs.suspected_cause_tag.as_deref()),
        (
            "applicable_subject.revision",
            obs.applicable_subject.revision.as_deref(),
        ),
        (
            "applicable_subject.subject_digest",
            obs.applicable_subject.subject_digest.as_deref(),
        ),
    ] {
        if let Some(val) = opt {
            check_redacted_scenario_text(&format!("observations[{idx}].{field}"), val)?;
        }
    }
    Ok(())
}

fn compute_failure_family_index_digest(
    idx: &FailureFamilyIndex,
) -> Result<String, error::DecapodError> {
    hash_json(&serde_json::json!({
        "schema_version": idx.schema_version,
        "signature_version": idx.signature_version,
        "signature_role": idx.signature_role,
        "common_root_cause_asserted": idx.common_root_cause_asserted,
        "grants_readiness": idx.grants_readiness,
        "grants_authority": idx.grants_authority,
        "closes_earlier_obligations": idx.closes_earlier_obligations,
        "raw_transcripts_collected": idx.raw_transcripts_collected,
        "total_input_observations": idx.total_input_observations,
        "total_distinct_occurrences": idx.total_distinct_occurrences,
        "duplicate_deliveries_collapsed": idx.duplicate_deliveries_collapsed,
        "missing_identity_observations": idx.missing_identity_observations,
        "identity_conflicts": idx.identity_conflicts,
        "classification_corrections_applied": idx.classification_corrections_applied,
        "unrelated_successful_calls_ignored": idx.unrelated_successful_calls_ignored,
        "truncated_input": idx.truncated_input,
        "families": idx.families,
    }))
}

/// Deterministically group comparable redacted failure observations into failure families by
/// `(verified_predicate, applicable_subject, signature_version, normalized_failure_signature)`
/// while preserving exact distinct occurrences, attempts, inputs, first/last observation times,
/// source/coverage metadata, classification corrections, recurrence after qualified repair,
/// identity conflicts, and missing-identity uncertainty (#2696, #2476, #2589).
pub fn group_failure_families(
    input: FailureFamilyGroupingInput,
) -> Result<FailureFamilyIndex, error::DecapodError> {
    let base_sig_version = if input.signature_version.trim().is_empty() {
        FAILURE_SIGNATURE_NORMALIZER_V1.to_string()
    } else {
        input.signature_version.trim().to_string()
    };
    if !matches!(
        base_sig_version.as_str(),
        FAILURE_SIGNATURE_NORMALIZER_V1 | FAILURE_SIGNATURE_NORMALIZER_V2
    ) {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FAILURE_SIGNATURE_VERSION_UNSUPPORTED: unsupported signature normalizer version '{base_sig_version}'"
        )));
    }
    if input.observations.len() > MAX_FAILURE_OBSERVATIONS {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FAILURE_OBSERVATIONS_EXCEEDED: {} observations exceed bounded cap ({MAX_FAILURE_OBSERVATIONS})",
            input.observations.len()
        )));
    }
    for (idx, obs) in input.observations.iter().enumerate() {
        validate_redacted_failure_observation(idx, obs)?;
    }
    for (idx, corr) in input.classification_corrections.iter().enumerate() {
        for (field, val) in [
            ("correction_id", corr.correction_id.as_str()),
            ("corrected_by", corr.corrected_by.as_str()),
            ("corrected_at", corr.corrected_at.as_str()),
            ("reason", corr.reason.as_str()),
            (
                "new_verified_predicate",
                corr.new_verified_predicate.as_str(),
            ),
        ] {
            if val.trim().is_empty() {
                return Err(error::DecapodError::ValidationError(format!(
                    "EVAL_FAILURE_CORRECTION_INVALID: classification_corrections[{idx}].{field} must be non-empty"
                )));
            }
            check_redacted_scenario_text(&format!("corrections[{idx}].{field}"), val)?;
        }
        if corr
            .target_delivery_identity
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
            && corr
                .target_source_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
        {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FAILURE_CORRECTION_INVALID: classification_corrections[{idx}] must target target_delivery_identity or target_source_ref"
            )));
        }
    }

    // Canonicalize valid independently verified repair records only.
    let mut verified_repairs: Vec<QualifiedRepairRecord> = input
        .qualified_repairs
        .into_iter()
        .filter(|r| {
            r.verified_independently
                && !r.repair_id.trim().is_empty()
                && !r.repair_revision.trim().is_empty()
                && !r.repair_proof_digest.trim().is_empty()
                && !r.verified_at.trim().is_empty()
        })
        .collect();
    verified_repairs.sort();
    verified_repairs.dedup();

    let mut corrections = input.classification_corrections;
    corrections.sort_by(|a, b| {
        a.corrected_at
            .cmp(&b.corrected_at)
            .then_with(|| a.correction_id.cmp(&b.correction_id))
    });

    #[derive(Clone)]
    struct PreparedObservation {
        delivery_identity: Option<String>,
        attempt_id: Option<String>,
        source_ref: String,
        source_kind: FailureObservationSourceKind,
        coverage_status: FailureCoverageStatus,
        verified_predicate: String,
        applicable_subject: FailureApplicableSubject,
        tool_name: String,
        input_digest: Option<String>,
        output_digest: String,
        error_code: Option<String>,
        redacted_message_summary: String,
        observed_at: String,
        suspected_cause_tag: Option<String>,
        initial_disposition: FailureOccurrenceDisposition,
        signature: NormalizedFailureSignature,
        classification_history: Vec<ClassificationRevisionEntry>,
        event_payload_digest: String,
        family_tuple: (String, FailureApplicableSubjectKey, String, String),
        family_id: String,
    }

    let total_input_observations = input.observations.len() as u32;
    let mut prepared = Vec::with_capacity(input.observations.len());
    let mut all_applied_corrections: BTreeSet<ClassificationRevisionEntry> = BTreeSet::new();

    for raw in input.observations {
        let delivery_identity = trim_non_empty(raw.delivery_identity);
        let attempt_id = trim_non_empty(raw.attempt_id);
        let source_ref = raw.source_ref.trim().to_string();
        let tool_name = raw.tool_name.trim().to_string();
        let input_digest = trim_non_empty(raw.input_digest);
        let output_digest = raw.output_digest.trim().to_string();
        let observed_at = raw.observed_at.trim().to_string();
        let suspected_cause_tag = trim_non_empty(raw.suspected_cause_tag);
        let redacted_message_summary = raw.redacted_message_summary.trim().to_string();
        let applicable_subject = FailureApplicableSubject {
            repo: raw.applicable_subject.repo.trim().to_string(),
            obligation_id: raw.applicable_subject.obligation_id.trim().to_string(),
            scope: raw.applicable_subject.scope.trim().to_string(),
            revision: trim_non_empty(raw.applicable_subject.revision),
            subject_digest: trim_non_empty(raw.applicable_subject.subject_digest),
        };

        let mut eff_predicate = raw.verified_predicate.trim().to_string();
        let mut eff_error_code = trim_non_empty(raw.error_code);
        let mut eff_sig_version = base_sig_version.clone();
        let mut eff_sig = normalize_failure_signature(
            &eff_sig_version,
            &eff_predicate,
            eff_error_code.as_deref(),
            &redacted_message_summary,
        )?;
        let mut classification_history = Vec::new();

        for corr in &corrections {
            let matches_delivery = corr
                .target_delivery_identity
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some_and(|target| delivery_identity.as_deref() == Some(target));
            let matches_source = corr
                .target_source_ref
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_some_and(|target| source_ref == target);
            if !matches_delivery && !matches_source {
                continue;
            }
            let next_pred = corr.new_verified_predicate.trim().to_string();
            let next_code = corr
                .new_error_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| eff_error_code.clone());
            let next_ver = corr
                .new_signature_version
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| eff_sig_version.clone());
            let next_sig = normalize_failure_signature(
                &next_ver,
                &next_pred,
                next_code.as_deref(),
                &redacted_message_summary,
            )?;
            let rev_entry = ClassificationRevisionEntry {
                correction_id: corr.correction_id.trim().to_string(),
                corrected_by: corr.corrected_by.trim().to_string(),
                corrected_at: corr.corrected_at.trim().to_string(),
                reason: corr.reason.trim().to_string(),
                original_verified_predicate: eff_predicate.clone(),
                original_error_code: eff_error_code.clone(),
                original_signature_version: eff_sig_version.clone(),
                original_signature: eff_sig.signature.clone(),
                new_verified_predicate: next_pred.clone(),
                new_error_code: next_code.clone(),
                new_signature_version: next_ver.clone(),
                new_signature: next_sig.signature.clone(),
            };
            all_applied_corrections.insert(rev_entry.clone());
            classification_history.push(rev_entry);
            eff_predicate = next_pred;
            eff_error_code = next_code;
            eff_sig_version = next_ver;
            eff_sig = next_sig;
        }

        let subject_key = applicable_subject.grouping_key();
        let family_tuple = (
            eff_predicate.clone(),
            subject_key.clone(),
            eff_sig.signature_version.clone(),
            eff_sig.signature.clone(),
        );
        let family_hash = hash_json(&serde_json::json!({
            "verified_predicate": &family_tuple.0,
            "applicable_subject": &family_tuple.1,
            "signature_version": &family_tuple.2,
            "normalized_failure_signature": &family_tuple.3,
        }))?;
        let family_id = format!("FAM_{}", family_hash[..16].to_uppercase());

        // Event payload digest binds every comparable semantic coordinate except delivery timestamp
        // so identical redeliveries with stable identity dedup cleanly while conflicting payloads
        // for the same delivery_identity are surfaced as explicit conflicts.
        let event_payload_digest = format!(
            "sha256:{}",
            hash_json(&serde_json::json!({
                "attempt_id": &attempt_id,
                "source_ref": &source_ref,
                "source_kind": raw.source_kind,
                "coverage_status": raw.coverage_status,
                "verified_predicate": &eff_predicate,
                "applicable_subject": &applicable_subject,
                "tool_name": &tool_name,
                "input_digest": &input_digest,
                "output_digest": &output_digest,
                "error_code": &eff_error_code,
                "redacted_message_summary": &redacted_message_summary,
                "suspected_cause_tag": &suspected_cause_tag,
                "classification_history": &classification_history,
            }))?
        );

        prepared.push(PreparedObservation {
            delivery_identity,
            attempt_id,
            source_ref,
            source_kind: raw.source_kind,
            coverage_status: raw.coverage_status,
            verified_predicate: eff_predicate,
            applicable_subject,
            tool_name,
            input_digest,
            output_digest,
            error_code: eff_error_code,
            redacted_message_summary,
            observed_at,
            suspected_cause_tag,
            initial_disposition: raw.disposition,
            signature: eff_sig,
            classification_history,
            event_payload_digest,
            family_tuple,
            family_id,
        });
    }

    // Sort deterministically before grouping so output is 100% invariant to input delivery order.
    prepared.sort_by(|a, b| {
        a.family_tuple
            .cmp(&b.family_tuple)
            .then_with(|| a.delivery_identity.cmp(&b.delivery_identity))
            .then_with(|| a.event_payload_digest.cmp(&b.event_payload_digest))
            .then_with(|| a.observed_at.cmp(&b.observed_at))
            .then_with(|| a.source_ref.cmp(&b.source_ref))
    });

    // Detect conflicting payloads sharing the same stable `delivery_identity` (no silent last-write-wins).
    let mut payloads_by_delivery_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut families_by_delivery_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut sources_by_delivery_id: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for obs in &prepared {
        if let Some(ref did) = obs.delivery_identity {
            payloads_by_delivery_id
                .entry(did.clone())
                .or_default()
                .insert(obs.event_payload_digest.clone());
            families_by_delivery_id
                .entry(did.clone())
                .or_default()
                .insert(obs.family_id.clone());
            sources_by_delivery_id
                .entry(did.clone())
                .or_default()
                .insert(obs.source_ref.clone());
        }
    }

    let mut conflicting_delivery_ids: BTreeSet<String> = BTreeSet::new();
    let mut identity_conflicts: Vec<FailureIdentityConflict> = Vec::new();
    for (did, payload_set) in &payloads_by_delivery_id {
        if payload_set.len() > 1 {
            conflicting_delivery_ids.insert(did.clone());
            identity_conflicts.push(FailureIdentityConflict {
                delivery_identity: did.clone(),
                family_ids: families_by_delivery_id
                    .get(did)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                conflicting_payload_digests: payload_set.iter().cloned().collect(),
                source_refs: sources_by_delivery_id
                    .get(did)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                detail: format!(
                    "delivery_identity '{}' observed with {} conflicting payloads; preserved all conflicting occurrences unresolved without last-write-wins",
                    did,
                    payload_set.len()
                ),
            });
        }
    }

    // Group into families while deduplicating ONLY on non-conflicting stable `delivery_identity`
    // + identical `event_payload_digest`. Missing identity NEVER deduplicates.
    let mut grouped_by_family: BTreeMap<
        (String, FailureApplicableSubjectKey, String, String),
        Vec<PreparedObservation>,
    > = BTreeMap::new();
    for obs in prepared {
        grouped_by_family
            .entry(obs.family_tuple.clone())
            .or_default()
            .push(obs);
    }

    let mut families = Vec::with_capacity(grouped_by_family.len());
    let mut total_distinct_occurrences = 0u32;
    let mut total_duplicates_collapsed = 0u32;
    let mut total_missing_identity = 0u32;

    // Count global unrelated successful calls (never allowed to close any earlier obligation).
    let unrelated_successful_calls_ignored =
        input.related_calls.iter().filter(|c| c.succeeded).count() as u32;

    for ((verified_predicate, subject_key, sig_version, norm_sig), items) in grouped_by_family {
        let family_id = items[0].family_id.clone();
        let normalized_failure_class = items[0].signature.normalized_failure_class.clone();

        // Repairs applicable to this family's exact `(verified_predicate, applicable_subject)`.
        let applicable_repairs: Vec<QualifiedRepairRecord> = verified_repairs
            .iter()
            .filter(|r| {
                r.verified_predicate == verified_predicate && r.applicable_subject == subject_key
            })
            .cloned()
            .collect();

        // Count later successful unrelated calls touching this repo/tool/obligation that were
        // explicitly refused from closing this family's earlier obligation.
        let family_tools: BTreeSet<&str> = items.iter().map(|i| i.tool_name.as_str()).collect();
        let family_first_obs = items
            .iter()
            .map(|i| i.observed_at.as_str())
            .min()
            .unwrap_or_default();
        let family_unrelated_successes = input
            .related_calls
            .iter()
            .filter(|c| {
                c.succeeded
                    && c.repo.trim() == subject_key.repo
                    && c.observed_at.as_str() >= family_first_obs
                    && (family_tools.contains(c.tool_name.trim())
                        || c.obligation_id.as_deref().map(str::trim)
                            == Some(subject_key.obligation_id.as_str())
                        || c.verified_predicate.as_deref().map(str::trim)
                            == Some(verified_predicate.as_str()))
            })
            .count() as u32;

        // Deduplicate ONLY when `delivery_identity` is `Some(did)` AND not conflicting AND
        // `event_payload_digest` matches.
        let mut stable_index: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut occurrences: Vec<PreservedFailureOccurrence> = Vec::new();
        let mut family_duplicates_collapsed = 0u32;
        let mut missing_ordinal = 0u32;

        for obs in &items {
            if let Some(ref did) = obs.delivery_identity {
                let is_conflict = conflicting_delivery_ids.contains(did);
                if !is_conflict
                    && let Some(&existing_idx) =
                        stable_index.get(&(did.clone(), obs.event_payload_digest.clone()))
                {
                    let existing = &mut occurrences[existing_idx];
                    existing.delivery_count = existing.delivery_count.saturating_add(1);
                    if obs.observed_at < existing.first_observed_at {
                        existing.first_observed_at = obs.observed_at.clone();
                    }
                    if obs.observed_at > existing.last_observed_at {
                        existing.last_observed_at = obs.observed_at.clone();
                    }
                    family_duplicates_collapsed = family_duplicates_collapsed.saturating_add(1);
                    continue;
                }

                let identity_status = if is_conflict {
                    OccurrenceIdentityStatus::ConflictingIdentity
                } else {
                    OccurrenceIdentityStatus::StableIdentity
                };
                let occ_key = if is_conflict {
                    format!(
                        "conflict:{}:{}",
                        did,
                        &obs.event_payload_digest[7..19.min(obs.event_payload_digest.len())]
                    )
                } else {
                    format!("id:{did}")
                };
                let (disposition, prior_repair_id) = resolve_occurrence_disposition(
                    obs.initial_disposition,
                    is_conflict,
                    &obs.observed_at,
                    obs.applicable_subject.revision.as_deref(),
                    &applicable_repairs,
                );
                let occ = PreservedFailureOccurrence {
                    occurrence_key: occ_key,
                    delivery_identity: Some(did.clone()),
                    identity_status,
                    attempt_id: obs.attempt_id.clone(),
                    source_ref: obs.source_ref.clone(),
                    source_kind: obs.source_kind,
                    advisory_only: obs.source_kind == FailureObservationSourceKind::MemoriaRecall,
                    coverage_status: obs.coverage_status,
                    verified_predicate: obs.verified_predicate.clone(),
                    applicable_subject: obs.applicable_subject.clone(),
                    tool_name: obs.tool_name.clone(),
                    input_digest: obs.input_digest.clone(),
                    output_digest: obs.output_digest.clone(),
                    error_code: obs.error_code.clone(),
                    redacted_message_summary: obs.redacted_message_summary.clone(),
                    normalized_message_template: obs.signature.normalized_message_template.clone(),
                    suspected_cause_tag: obs.suspected_cause_tag.clone(),
                    first_observed_at: obs.observed_at.clone(),
                    last_observed_at: obs.observed_at.clone(),
                    delivery_count: 1,
                    disposition,
                    classification_corrected: !obs.classification_history.is_empty(),
                    classification_history: obs.classification_history.clone(),
                    prior_repair_id,
                    event_payload_digest: obs.event_payload_digest.clone(),
                };
                let idx = occurrences.len();
                occurrences.push(occ);
                if !is_conflict {
                    stable_index.insert((did.clone(), obs.event_payload_digest.clone()), idx);
                }
            } else {
                // Missing stable identity: NEVER deduplicate!
                missing_ordinal += 1;
                let (disposition, prior_repair_id) = resolve_occurrence_disposition(
                    obs.initial_disposition,
                    false,
                    &obs.observed_at,
                    obs.applicable_subject.revision.as_deref(),
                    &applicable_repairs,
                );
                // Missing-identity occurrences cannot be closed by a prior repair alone unless
                // explicitly unresolved/recurred — keep missing identity unresolved when unconfirmed.
                let final_disp = match disposition {
                    FailureOccurrenceDisposition::QualifiedRepairRecorded => {
                        FailureOccurrenceDisposition::Unresolved
                    }
                    other => other,
                };
                occurrences.push(PreservedFailureOccurrence {
                    occurrence_key: format!(
                        "missing_identity:{}:{missing_ordinal}",
                        &obs.event_payload_digest[7..19.min(obs.event_payload_digest.len())]
                    ),
                    delivery_identity: None,
                    identity_status: OccurrenceIdentityStatus::MissingStableIdentity,
                    attempt_id: obs.attempt_id.clone(),
                    source_ref: obs.source_ref.clone(),
                    source_kind: obs.source_kind,
                    advisory_only: obs.source_kind == FailureObservationSourceKind::MemoriaRecall,
                    coverage_status: obs.coverage_status,
                    verified_predicate: obs.verified_predicate.clone(),
                    applicable_subject: obs.applicable_subject.clone(),
                    tool_name: obs.tool_name.clone(),
                    input_digest: obs.input_digest.clone(),
                    output_digest: obs.output_digest.clone(),
                    error_code: obs.error_code.clone(),
                    redacted_message_summary: obs.redacted_message_summary.clone(),
                    normalized_message_template: obs.signature.normalized_message_template.clone(),
                    suspected_cause_tag: obs.suspected_cause_tag.clone(),
                    first_observed_at: obs.observed_at.clone(),
                    last_observed_at: obs.observed_at.clone(),
                    delivery_count: 1,
                    disposition: final_disp,
                    classification_corrected: !obs.classification_history.is_empty(),
                    classification_history: obs.classification_history.clone(),
                    prior_repair_id,
                    event_payload_digest: obs.event_payload_digest.clone(),
                });
            }
        }

        occurrences.sort_by(|a, b| {
            a.first_observed_at
                .cmp(&b.first_observed_at)
                .then_with(|| a.occurrence_key.cmp(&b.occurrence_key))
                .then_with(|| a.event_payload_digest.cmp(&b.event_payload_digest))
        });

        let distinct_occurrence_count = occurrences.len() as u32;
        let total_delivered_events = items.len() as u32;
        let missing_identity_count = occurrences
            .iter()
            .filter(|o| o.identity_status == OccurrenceIdentityStatus::MissingStableIdentity)
            .count() as u32;
        let identity_conflict_count = occurrences
            .iter()
            .filter(|o| o.identity_status == OccurrenceIdentityStatus::ConflictingIdentity)
            .count() as u32;

        let mut distinct_attempt_ids = BTreeSet::new();
        let mut distinct_input_digests = BTreeSet::new();
        let mut unknown_input_count = 0u32;
        let mut distinct_output_digests = BTreeSet::new();
        let mut distinct_revisions = BTreeSet::new();
        let mut distinct_suspected_causes = BTreeSet::new();
        let mut source_refs = BTreeSet::new();
        let mut source_kinds = BTreeSet::new();
        let mut coverage_statuses = BTreeSet::new();
        let mut first_observed_at = occurrences[0].first_observed_at.clone();
        let mut last_observed_at = occurrences[0].last_observed_at.clone();
        let mut unresolved_disposition_count = 0u32;
        let mut recurrence_count = 0u32;
        let mut all_have_attempt_id = true;

        for occ in &occurrences {
            if let Some(ref aid) = occ.attempt_id {
                distinct_attempt_ids.insert(aid.clone());
            } else {
                all_have_attempt_id = false;
            }
            if let Some(ref ind) = occ.input_digest {
                distinct_input_digests.insert(ind.clone());
            } else {
                unknown_input_count += 1;
            }
            distinct_output_digests.insert(occ.output_digest.clone());
            if let Some(ref rev) = occ.applicable_subject.revision {
                distinct_revisions.insert(rev.clone());
            }
            if let Some(ref cause) = occ.suspected_cause_tag {
                distinct_suspected_causes.insert(cause.clone());
            }
            source_refs.insert(occ.source_ref.clone());
            source_kinds.insert(occ.source_kind);
            coverage_statuses.insert(occ.coverage_status);
            if occ.first_observed_at < first_observed_at {
                first_observed_at = occ.first_observed_at.clone();
            }
            if occ.last_observed_at > last_observed_at {
                last_observed_at = occ.last_observed_at.clone();
            }
            if occ.disposition.is_unresolved() {
                unresolved_disposition_count += 1;
            }
            if occ.disposition == FailureOccurrenceDisposition::RecurredAfterQualifiedRepair {
                recurrence_count += 1;
            }
        }

        let distinct_attempt_count_exact =
            missing_identity_count == 0 && identity_conflict_count == 0 && all_have_attempt_id;
        let changed_inputs_detected = distinct_input_digests.len() > 1;
        let coverage_complete = !input.truncated_input
            && coverage_statuses.len() == 1
            && coverage_statuses.contains(&FailureCoverageStatus::Complete);
        let recurred_after_qualified_repair = recurrence_count > 0;
        let obligation_status = if identity_conflict_count > 0 {
            FamilyObligationStatus::ConflictedUnresolved
        } else if recurred_after_qualified_repair {
            FamilyObligationStatus::ReopenedByRecurrence
        } else if unresolved_disposition_count == 0 && !applicable_repairs.is_empty() {
            FamilyObligationStatus::QualifiedRepairRecorded
        } else {
            FamilyObligationStatus::Unresolved
        };

        total_distinct_occurrences += distinct_occurrence_count;
        total_duplicates_collapsed += family_duplicates_collapsed;
        total_missing_identity += missing_identity_count;

        families.push(FailureFamily {
            family_id,
            verified_predicate,
            applicable_subject: subject_key,
            signature_version: sig_version,
            normalized_failure_signature: norm_sig,
            normalized_failure_class,
            signature_role: "investigation_index_only".to_string(),
            common_root_cause_asserted: false,
            grants_readiness: false,
            grants_authority: false,
            distinct_occurrence_count,
            total_delivered_events,
            duplicate_deliveries_collapsed: family_duplicates_collapsed,
            missing_identity_count,
            identity_conflict_count,
            distinct_attempt_count_exact,
            distinct_attempt_ids: distinct_attempt_ids.into_iter().collect(),
            distinct_input_digests: distinct_input_digests.into_iter().collect(),
            unknown_input_count,
            changed_inputs_detected,
            distinct_output_digests: distinct_output_digests.into_iter().collect(),
            distinct_revisions: distinct_revisions.into_iter().collect(),
            distinct_suspected_causes: distinct_suspected_causes.into_iter().collect(),
            first_observed_at,
            last_observed_at,
            source_refs: source_refs
                .into_iter()
                .take(MAX_FAMILY_SOURCE_REFS)
                .collect(),
            source_kinds: source_kinds.into_iter().collect(),
            coverage_statuses: coverage_statuses.into_iter().collect(),
            coverage_complete,
            unresolved_disposition_count,
            obligation_status,
            recurred_after_qualified_repair,
            recurrence_count,
            prior_qualified_repairs: applicable_repairs,
            unrelated_success_ignored_count: family_unrelated_successes,
            occurrences,
        });
    }

    let mut index = FailureFamilyIndex {
        schema_version: FAILURE_FAMILY_INDEX_SCHEMA.to_string(),
        signature_version: base_sig_version,
        signature_role: "investigation_index_only".to_string(),
        common_root_cause_asserted: false,
        grants_readiness: false,
        grants_authority: false,
        closes_earlier_obligations: false,
        raw_transcripts_collected: false,
        total_input_observations,
        total_distinct_occurrences,
        duplicate_deliveries_collapsed: total_duplicates_collapsed,
        missing_identity_observations: total_missing_identity,
        identity_conflicts,
        classification_corrections_applied: all_applied_corrections.into_iter().collect(),
        unrelated_successful_calls_ignored,
        truncated_input: input.truncated_input,
        families,
        index_digest: String::new(),
    };
    index.index_digest = compute_failure_family_index_digest(&index)?;
    Ok(index)
}

fn resolve_occurrence_disposition(
    initial: FailureOccurrenceDisposition,
    is_conflict: bool,
    observed_at: &str,
    revision: Option<&str>,
    applicable_repairs: &[QualifiedRepairRecord],
) -> (FailureOccurrenceDisposition, Option<String>) {
    if is_conflict {
        return (FailureOccurrenceDisposition::ConflictUnresolved, None);
    }
    if applicable_repairs.is_empty() {
        return (
            match initial {
                FailureOccurrenceDisposition::QualifiedRepairRecorded => {
                    // Self-declared repair without an independently verified QualifiedRepairRecord
                    // cannot close an obligation.
                    FailureOccurrenceDisposition::Unresolved
                }
                other => other,
            },
            None,
        );
    }
    // Check if this failure occurred AFTER any independently verified qualified repair.
    let mut latest_prior_repair: Option<&QualifiedRepairRecord> = None;
    for repair in applicable_repairs {
        let occurred_after = observed_at > repair.verified_at.as_str()
            || (observed_at >= repair.verified_at.as_str()
                && revision.is_some_and(|rev| rev != repair.repair_revision.as_str()));
        if occurred_after {
            latest_prior_repair = Some(repair);
        }
    }
    if let Some(prior) = latest_prior_repair {
        return (
            FailureOccurrenceDisposition::RecurredAfterQualifiedRepair,
            Some(prior.repair_id.clone()),
        );
    }
    // Otherwise, this observation predates or coincides with an independently verified repair.
    let matching_repair = applicable_repairs
        .iter()
        .find(|r| observed_at <= r.verified_at.as_str())
        .or_else(|| applicable_repairs.last());
    match matching_repair {
        Some(r) => (
            FailureOccurrenceDisposition::QualifiedRepairRecorded,
            Some(r.repair_id.clone()),
        ),
        None => (initial, None),
    }
}

/// Fail-closed integrity & non-authority verification for a [`FailureFamilyIndex`] (#2696).
pub fn verify_failure_family_index(index: &FailureFamilyIndex) -> Result<(), error::DecapodError> {
    if index.schema_version != FAILURE_FAMILY_INDEX_SCHEMA {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FAILURE_FAMILY_SCHEMA_MISMATCH: expected '{FAILURE_FAMILY_INDEX_SCHEMA}', got '{}'",
            index.schema_version
        )));
    }
    if index.signature_role != "investigation_index_only"
        || index.common_root_cause_asserted
        || index.grants_readiness
        || index.grants_authority
        || index.closes_earlier_obligations
        || index.raw_transcripts_collected
    {
        return Err(error::DecapodError::ValidationError(
            "EVAL_FAILURE_FAMILY_AUTHORITY_VIOLATION: failure family index must remain investigation_index_only with common_root_cause_asserted=false, grants_readiness=false, grants_authority=false, closes_earlier_obligations=false, raw_transcripts_collected=false".to_string(),
        ));
    }
    for fam in &index.families {
        if fam.signature_role != "investigation_index_only"
            || fam.common_root_cause_asserted
            || fam.grants_readiness
            || fam.grants_authority
        {
            return Err(error::DecapodError::ValidationError(format!(
                "EVAL_FAILURE_FAMILY_AUTHORITY_VIOLATION: family '{}' violated non-authority / investigation-index invariants",
                fam.family_id
            )));
        }
    }
    let expected = compute_failure_family_index_digest(index)?;
    if expected != index.index_digest {
        return Err(error::DecapodError::ValidationError(format!(
            "EVAL_FAILURE_FAMILY_TAMPERED: index_digest '{}' != computed '{expected}'",
            index.index_digest
        )));
    }
    Ok(())
}

/// Metadata binding an existing Decapod artifact into a bounded [`RedactedFailureObservation`]
/// without collecting raw transcripts (#2696).
#[derive(Debug, Clone)]
pub struct FailureObservationContext {
    pub verified_predicate: String,
    pub obligation_id: String,
    pub scope: String,
    pub tool_name: String,
    pub coverage_status: FailureCoverageStatus,
    pub error_code: Option<String>,
    pub suspected_cause_tag: Option<String>,
}

/// Project an existing failed [`EvalRun`] + [`EvalPlan`] into a bounded [`RedactedFailureObservation`]
/// retaining its exact `eval_run:<plan_id>:<run_id>` source reference (#2696).
pub fn failure_observation_from_eval_run(
    plan: &EvalPlan,
    run: &EvalRun,
    ctx: &FailureObservationContext,
    redacted_message_summary: &str,
) -> Result<RedactedFailureObservation, error::DecapodError> {
    let obs_digest = effective_observation_digest(run)?;
    let repo = run
        .subject_repo
        .clone()
        .or_else(|| plan.subject_repo.clone())
        .unwrap_or_else(|| "unknown-repo".to_string());
    let revision = run.subject_revision.clone().or_else(|| {
        if run.variant == "baseline" {
            plan.baseline_revision.clone()
        } else {
            plan.candidate_revision.clone()
        }
    });
    let subject_digest = run.subject_digest.clone().or_else(|| {
        if run.variant == "baseline" {
            plan.baseline_subject_digest.clone()
        } else {
            plan.candidate_subject_digest.clone()
        }
    });
    let obs = RedactedFailureObservation {
        delivery_identity: Some(format!("eval_run:{}:{}", plan.plan_id, run.run_id)),
        attempt_id: Some(format!("{}:attempt:{}", run.run_id, run.attempt_index)),
        source_ref: format!("eval_run:{}:{}", plan.plan_id, run.run_id),
        source_kind: FailureObservationSourceKind::EvalRun,
        coverage_status: ctx.coverage_status,
        verified_predicate: ctx.verified_predicate.clone(),
        applicable_subject: FailureApplicableSubject {
            repo,
            obligation_id: ctx.obligation_id.clone(),
            scope: ctx.scope.clone(),
            revision,
            subject_digest,
        },
        tool_name: ctx.tool_name.clone(),
        input_digest: run.input_digest.clone(),
        output_digest: format!("sha256:{obs_digest}"),
        error_code: ctx.error_code.clone(),
        redacted_message_summary: redacted_message_summary.to_string(),
        observed_at: run.ingested_at.clone(),
        suspected_cause_tag: ctx.suspected_cause_tag.clone(),
        disposition: FailureOccurrenceDisposition::Unresolved,
    };
    validate_redacted_failure_observation(0, &obs)?;
    Ok(obs)
}

/// Project an existing [`crate::core::interop::portable_observation::ImportedPortableObservation`]
/// into a bounded [`RedactedFailureObservation`] retaining its `observation_ref` (#2696).
pub fn failure_observation_from_portable_observation(
    imported: &crate::core::interop::portable_observation::ImportedPortableObservation,
    ctx: &FailureObservationContext,
    input_digest: Option<String>,
    output_digest: &str,
) -> Result<RedactedFailureObservation, error::DecapodError> {
    let sa = &imported.signer_asserted;
    let delivery_identity = if sa.event_id.trim().is_empty() {
        None
    } else {
        Some(format!("portable_evt:{}", sa.event_id.trim()))
    };
    let obs = RedactedFailureObservation {
        delivery_identity,
        attempt_id: sa.run_id.clone(),
        source_ref: imported.observation_ref.clone(),
        source_kind: FailureObservationSourceKind::PortableObservation,
        coverage_status: ctx.coverage_status,
        verified_predicate: ctx.verified_predicate.clone(),
        applicable_subject: FailureApplicableSubject {
            repo: sa
                .subject_repo
                .clone()
                .unwrap_or_else(|| "unknown-repo".to_string()),
            obligation_id: ctx.obligation_id.clone(),
            scope: sa.scope.clone().unwrap_or_else(|| ctx.scope.clone()),
            revision: sa.revision.clone(),
            subject_digest: sa.tree.clone(),
        },
        tool_name: sa.action.clone().unwrap_or_else(|| ctx.tool_name.clone()),
        input_digest,
        output_digest: output_digest.to_string(),
        error_code: ctx.error_code.clone(),
        redacted_message_summary: sa
            .summary
            .clone()
            .unwrap_or_else(|| "portable failure observation".to_string()),
        observed_at: sa
            .recorded_at
            .clone()
            .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string()),
        suspected_cause_tag: ctx.suspected_cause_tag.clone(),
        disposition: FailureOccurrenceDisposition::Unresolved,
    };
    validate_redacted_failure_observation(0, &obs)?;
    Ok(obs)
}

/// Project an existing [`crate::core::fleet_workforce::IncidentRootCauseBundle`] into a bounded
/// [`RedactedFailureObservation`] retaining its `incident:<incident_id>` source reference (#2696).
pub fn failure_observation_from_incident_bundle(
    bundle: &crate::core::fleet_workforce::IncidentRootCauseBundle,
    ctx: &FailureObservationContext,
    input_digest: Option<String>,
    output_digest: &str,
    observed_at: &str,
) -> Result<RedactedFailureObservation, error::DecapodError> {
    let obs = RedactedFailureObservation {
        delivery_identity: Some(format!("incident:{}", bundle.incident_id)),
        attempt_id: bundle.counterexample_ids.first().cloned(),
        source_ref: format!("incident:{}", bundle.incident_id),
        source_kind: FailureObservationSourceKind::IncidentBundle,
        coverage_status: ctx.coverage_status,
        verified_predicate: ctx.verified_predicate.clone(),
        applicable_subject: FailureApplicableSubject {
            repo: bundle.repo_id.clone(),
            obligation_id: ctx.obligation_id.clone(),
            scope: ctx.scope.clone(),
            revision: Some(bundle.culprit_commit_sha.clone()),
            subject_digest: None,
        },
        tool_name: ctx.tool_name.clone(),
        input_digest,
        output_digest: output_digest.to_string(),
        error_code: ctx.error_code.clone(),
        redacted_message_summary: bundle.root_cause_summary.clone(),
        observed_at: observed_at.to_string(),
        suspected_cause_tag: ctx.suspected_cause_tag.clone(),
        disposition: FailureOccurrenceDisposition::Unresolved,
    };
    validate_redacted_failure_observation(0, &obs)?;
    Ok(obs)
}
