use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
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
}

#[derive(Copy, Clone, Debug, ValueEnum)]
pub enum BucketMode {
    Deterministic,
    AgentAssisted,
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
    pub recorded_at: String,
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
    pub status: String,
    pub failure_reason: Option<String>,
    pub duration_ms: u64,
    pub cost_usd: Option<f64>,
    pub trace_bundle_ref: Option<String>,
    pub verdict_ref: Option<String>,
    #[serde(default)]
    pub latest_judge_outcome: Option<JudgeOutcome>,
    #[serde(default)]
    pub verdict_history: Vec<EvalVerdictHistoryEntry>,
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
    success: bool,
    explanation: String,
    #[serde(default)]
    failure_reason: Option<String>,
    #[serde(default)]
    reached_captcha: bool,
    #[serde(default)]
    impossible_task: bool,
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

            let mut task_refs_sorted = task_refs;
            task_refs_sorted.sort();
            task_refs_sorted.dedup();

            let plan_hash = hash_json(&serde_json::json!({
                "task_set_id": task_set_id,
                "task_refs": task_refs_sorted,
                "runs_per_variant": runs_per_variant,
                "settings": settings,
            }))?;
            let plan_id = format!("P_{}", &plan_hash[..12].to_uppercase());

            let plan = EvalPlan {
                schema_version: "1.0.0".to_string(),
                kind: "EVAL_PLAN".to_string(),
                plan_id: plan_id.clone(),
                task_set_id,
                task_refs: task_refs_sorted,
                runs_per_variant,
                created_at: time::now_epoch_z(),
                settings,
                plan_hash,
            };

            let path = write_json(eval_plan_path(store, &plan_id), &plan)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.plan",
                    "status": "ok",
                    "plan_id": plan.plan_id,
                    "plan_hash": plan.plan_hash,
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
        } => {
            let plan = load_plan(store, &plan_id)?;
            let status = normalize_status(&status)?;
            let trace_bundle_ref = if let Some(trace_file) = trace_file {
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
                let trace_path = write_json(eval_trace_path(store, &resolved_trace_id), &trace)?;
                Some(trace_path)
            } else {
                None
            };

            let existing_run_path = eval_run_path(store, &run_id);
            let (
                preserved_verdict_ref,
                preserved_outcome,
                preserved_history,
                preserved_ingested_at,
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
                (
                    existing.verdict_ref,
                    existing.latest_judge_outcome,
                    existing.verdict_history,
                    Some(existing.ingested_at),
                )
            } else {
                (None, None, Vec::new(), None)
            };

            let mut run = EvalRun {
                schema_version: "2.0.0".to_string(),
                kind: "EVAL_RUN".to_string(),
                run_id: run_id.clone(),
                plan_id: plan.plan_id,
                variant,
                task_ref,
                attempt_index,
                status,
                failure_reason,
                duration_ms,
                cost_usd,
                trace_bundle_ref,
                verdict_ref: preserved_verdict_ref,
                latest_judge_outcome: preserved_outcome,
                verdict_history: preserved_history,
                ingested_at: preserved_ingested_at.unwrap_or_else(time::now_epoch_z),
                run_hash: String::new(),
            };
            run.run_hash = hash_json(&serde_json::to_value(&run).unwrap())?;

            let path = write_json(existing_run_path, &run)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "cmd": "eval.ingest-run",
                    "status": "ok",
                    "path": path,
                    "run_id": run_id,
                    "run_hash": run.run_hash,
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
        } => {
            let plan = load_plan(store, &plan_id)?;
            let mut run = load_run(store, &run_id)?;
            if run.plan_id != plan.plan_id {
                return Err(error::DecapodError::ValidationError(format!(
                    "run '{}' belongs to plan '{}', not '{}'",
                    run_id, run.plan_id, plan.plan_id
                )));
            }

            let judge_attempt = (run.verdict_history.len() as u32) + 1;
            let supersedes_verdict_id = run.verdict_history.last().map(|h| h.verdict_id.clone());

            if let Some(delay_ms) = simulate_delay_ms {
                if delay_ms > timeout_ms {
                    let failure_reason = format!("judge_timeout: {delay_ms}ms > {timeout_ms}ms");
                    let explanation =
                        format!("Judge execution exceeded timeout ({delay_ms}ms > {timeout_ms}ms)");
                    let input_digest = hash_bytes(
                        format!("timeout:{plan_id}:{run_id}:{delay_ms}:{timeout_ms}").as_bytes(),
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

            let input_digest = hash_bytes(payload_text.as_bytes());
            let parsed_input = serde_json::from_str::<JudgeInput>(&payload_text)
                .map_err(|e| format!("EVAL_JUDGE_JSON_CONTRACT_ERROR: malformed judge JSON: {e}"))
                .and_then(|input| {
                    if input.explanation.trim().is_empty() {
                        Err(
                            "EVAL_JUDGE_JSON_CONTRACT_ERROR: explanation must be non-empty"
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

            // Idempotent duplicate delivery of the exact same judged input on the same run
            if let Some(last) = run.verdict_history.last()
                && last.outcome == JudgeOutcome::Judged
                && last.input_digest == input_digest
                && last.success == input.success
                && let Some(existing_path) = run.verdict_ref.as_deref()
                && Path::new(existing_path).exists()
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
                judge_attempt,
                supersedes_verdict_id,
                outcome: JudgeOutcome::Judged,
                success: input.success,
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
                success: input.success,
                failure_reason: input.failure_reason,
                input_digest,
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
        } => {
            let plan = load_plan(store, &plan_id)?;
            let runs = load_all_runs_for_plan_from_store_root(&store.root, &plan_id)?;

            let (baseline_cov, baseline_scores) =
                evaluate_variant_coverage(&store.root, &plan, &runs, &baseline_variant);
            let (candidate_cov, candidate_scores) =
                evaluate_variant_coverage(&store.root, &plan, &runs, &candidate_variant);

            if baseline_cov.observed_runs == 0 && candidate_cov.observed_runs == 0 {
                return Err(error::DecapodError::ValidationError(format!(
                    "aggregate requires observed runs for both variants (baseline_observed={}, candidate_observed={})",
                    baseline_cov.observed_runs, candidate_cov.observed_runs
                )));
            }

            if let Some(base_agg_id) = baseline_aggregate_id {
                let base = load_aggregate(store, &base_agg_id)?;
                if base.plan_hash != plan.plan_hash && !acknowledge_setting_drift {
                    return Err(error::DecapodError::ValidationError(format!(
                        "EVAL_SETTINGS_MISMATCH: baseline aggregate '{}' has different plan hash ({} != {}). Use --acknowledge-setting-drift to force comparison.",
                        base_agg_id, base.plan_hash, plan.plan_hash
                    )));
                }
            }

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

            let regression_flag = ci_high < 0.0;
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

            let mut agg = EvalAggregate {
                schema_version: "2.0.0".to_string(),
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
    }
    Ok(())
}

pub fn schema() -> serde_json::Value {
    serde_json::json!({
        "name": "eval",
        "version": "0.1.0",
        "description": "Variance-aware evaluation artifacts and promotion gates",
        "commands": [
            {"name": "plan", "parameters": ["task_set_id", "task_refs", "runs_per_variant", "settings"]},
            {"name": "ingest-run", "parameters": ["plan_id", "run_id", "variant", "task_ref", "status", "trace"]},
            {"name": "judge", "parameters": ["plan_id", "run_id", "json", "timeout_ms"]},
            {"name": "aggregate", "parameters": ["plan_id", "baseline_variant", "candidate_variant", "iterations"]},
            {"name": "gate", "parameters": ["aggregate_id", "min_runs", "max_regression", "mark_required"]},
            {"name": "bucket-failures", "parameters": ["plan_id", "variant", "mode"]}
        ],
        "artifacts": ["EVAL_PLAN", "EVAL_RUN", "EVAL_VERDICT", "EVAL_AGGREGATE", "TRACE_BUNDLE", "FAILURE_BUCKETS"],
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

    // If the underlying plan exists in the store, verify the aggregate still matches
    // live runs/verdicts so post-aggregation timeouts, deletions, or tampering cannot pass.
    let plan_path = eval_plan_path_from_store_root(store_root, &aggregate.plan_id);
    if plan_path.exists()
        && let (Some(stored_base), Some(stored_cand)) =
            (&aggregate.baseline_coverage, &aggregate.candidate_coverage)
    {
        match load_plan_from_store_root(store_root, &aggregate.plan_id) {
            Ok(plan) => {
                if plan.plan_hash != aggregate.plan_hash {
                    reasons.push(format!(
                        "EVAL_AGGREGATE_STALE_PLAN: aggregate '{}' plan_hash ({}) differs from stored plan '{}' ({}); recompute aggregate",
                        aggregate.aggregate_id, aggregate.plan_hash, plan.plan_id, plan.plan_hash
                    ));
                } else {
                    match load_all_runs_for_plan_from_store_root(store_root, &aggregate.plan_id) {
                        Ok(runs) => {
                            let (live_base, _) = evaluate_variant_coverage(
                                store_root,
                                &plan,
                                &runs,
                                &aggregate.baseline_variant,
                            );
                            let (live_cand, _) = evaluate_variant_coverage(
                                store_root,
                                &plan,
                                &runs,
                                &aggregate.candidate_variant,
                            );
                            if &live_base != stored_base || &live_cand != stored_cand {
                                reasons.push(format!(
                                    "EVAL_AGGREGATE_STALE_EVIDENCE: underlying runs/verdicts for plan '{}' diverged from aggregate '{}'; recompute with 'decapod qa eval aggregate'",
                                    aggregate.plan_id, aggregate.aggregate_id
                                ));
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
    verify_verdict_hash(verdict)
}

fn resolve_run_judgment(store_root: &Path, run: &EvalRun) -> ResolvedJudgment {
    let candidate_path = match run.verdict_ref.as_deref() {
        Some(ref_path) => PathBuf::from(ref_path),
        None => {
            let default_path = eval_verdict_path_from_store_root(store_root, &run.run_id);
            if !default_path.exists() {
                return match run.latest_judge_outcome {
                    Some(JudgeOutcome::JudgeTimeout) => ResolvedJudgment::JudgeTimeout {
                        failure_reason: Some("judge_timeout".to_string()),
                    },
                    Some(JudgeOutcome::MalformedInput) => ResolvedJudgment::MalformedInput,
                    Some(JudgeOutcome::UnavailableEvidence) => {
                        ResolvedJudgment::UnavailableEvidence
                    }
                    Some(JudgeOutcome::Judged) => ResolvedJudgment::UnavailableEvidence,
                    Some(JudgeOutcome::PendingJudgment) | None => ResolvedJudgment::PendingJudgment,
                };
            }
            default_path
        }
    };

    let Ok(raw) = fs::read_to_string(&candidate_path) else {
        return ResolvedJudgment::UnavailableEvidence;
    };
    let Ok(verdict) = serde_json::from_str::<EvalVerdict>(&raw) else {
        return ResolvedJudgment::UnavailableEvidence;
    };
    if !verdict_matches_run(&verdict, run) {
        return ResolvedJudgment::UnavailableEvidence;
    }
    if verdict.timed_out || verdict.outcome == JudgeOutcome::JudgeTimeout {
        return ResolvedJudgment::JudgeTimeout {
            failure_reason: verdict.failure_reason,
        };
    }
    match verdict.outcome {
        JudgeOutcome::Judged => ResolvedJudgment::Judged {
            success: verdict.success,
            failure_reason: verdict.failure_reason,
        },
        JudgeOutcome::JudgeTimeout => ResolvedJudgment::JudgeTimeout {
            failure_reason: verdict.failure_reason,
        },
        JudgeOutcome::MalformedInput => ResolvedJudgment::MalformedInput,
        JudgeOutcome::PendingJudgment => ResolvedJudgment::PendingJudgment,
        JudgeOutcome::UnavailableEvidence => ResolvedJudgment::UnavailableEvidence,
    }
}

fn evaluate_variant_coverage(
    store_root: &Path,
    plan: &EvalPlan,
    runs: &[EvalRun],
    variant: &str,
) -> (VariantEvalSummary, Vec<f64>) {
    let variant_runs: Vec<&EvalRun> = runs
        .iter()
        .filter(|r| r.plan_id == plan.plan_id && r.variant == variant)
        .collect();
    let observed_runs = variant_runs.len() as u32;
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

    for run in variant_runs {
        let had_prior_timeout = run
            .verdict_history
            .iter()
            .any(|h| h.outcome == JudgeOutcome::JudgeTimeout || h.timed_out);
        match resolve_run_judgment(store_root, run) {
            ResolvedJudgment::Judged { success, .. } => {
                judged_runs += 1;
                if success {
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
    )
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
