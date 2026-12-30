//! Thin cooperative host adapter. Every operation delegates to an existing
//! kernel owner; this is neither an agent runtime nor an alternate policy path.
use crate::core::bounded_process::{BoundedCommand, Cancellation, ProcessLimits, Termination};
use crate::core::{agent_eval, error::DecapodError, mentor::reflection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::{Component, Path};
use std::process::Command;
use std::time::{Duration, Instant};

const MAX_PROMPT_BYTES: usize = 1024 * 1024;
const MAX_BATCH_ITEMS: usize = 64;
const MAX_HOST_DUTIES: usize = 32;
const HOST_REPORTED_EVIDENCE_PROVENANCE: &str =
    "host_reported_evidence; not independently verified completion";
const ALLOWED_HOST_ADMINISTERED_DUTIES: &[&str] = &[
    "prompt_eval",
    "docs_ingest",
    "session_acquire",
    "agent_init",
    "context_resolve",
    "task_claim",
    "workspace_ensure",
    "orientation",
    "trajectory_record",
    "checkpoint",
    "validate",
];

#[derive(Debug, clap::Args)]
pub struct Cli {
    /// Bounded private JSON request; raw prompts/results are never stored here.
    #[clap(long)]
    pub input: std::path::PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema_version: String,
    pub agent_id: String,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    pub boundary: Boundary,
}
fn default_timeout() -> u64 {
    120
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Boundary {
    Prompt {
        text: String,
    },
    Initialize,
    Context {
        params: crate::core::rpc::ContextResolveParams,
    },
    CreateTask {
        title: String,
        description: String,
    },
    ClaimTask {
        task_id: String,
    },
    Workspace {
        branch: String,
    },
    WorkspaceAttach {
        task_id: String,
        #[serde(default)]
        external_ref: Option<String>,
    },
    WorkspaceDetach,
    ToolAdmission {
        reflection: reflection::Request,
    },
    ToolResult {
        run_id: String,
        observation_sha256: String,
        exit_code: i32,
    },
    Escalation {
        reflection: reflection::Request,
    },
    Completion,
    Resume {
        run_id: String,
        checkpoint_id: String,
    },
    BeginRun {
        prompt: String,
        #[serde(default)]
        task_id: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        host_administered_duties: Option<Vec<String>>,
    },
    RecordEvidence {
        run_id: String,
        #[serde(default)]
        modified_files: Vec<String>,
        #[serde(default)]
        checks: Vec<String>,
        #[serde(default)]
        observations: Vec<String>,
        #[serde(default)]
        observation_sha256: Option<String>,
    },
    Finalize {
        #[serde(default)]
        run_id: Option<String>,
        #[serde(default)]
        checkpoint_id: Option<String>,
        #[serde(default)]
        summary: Option<String>,
        #[serde(default)]
        validate: Option<bool>,
    },
    ImportPortableObservation {
        raw_envelope_json: String,
        #[serde(default)]
        trusted_signers: Vec<crate::core::interop::portable_observation::TrustedSignerKey>,
        local_context: crate::core::interop::portable_observation::LocalObservationContext,
        #[serde(default = "default_verifier_available")]
        verifier_available: bool,
    },
    ExportPortableObservation {
        raw_envelope_sha256: String,
    },
}
fn default_verifier_available() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub schema_version: &'static str,
    pub agent_id: String,
    pub boundary: String,
    pub kernel_sha256: String,
    pub native_exit_success: bool,
    pub native_exit_code: Option<i32>,
    pub kernel_execution_blocked: Option<bool>,
    pub native_result: Value,
    pub redacted_stderr: String,
    pub publication_ready: bool,
    pub merge_authorized: bool,
    pub limitations: &'static str,
}

fn invalid(message: &str) -> DecapodError {
    DecapodError::ValidationError(message.into())
}
fn is_secret_free(value: &str) -> bool {
    crate::core::trace::redact_string(value) == value
        && crate::core::db_maintenance::redact_secrets(value) == value
}
fn redact_output(value: &str) -> String {
    crate::core::db_maintenance::redact_secrets(&crate::core::trace::redact_string(value))
}
fn label(value: &str) -> bool {
    is_secret_free(value)
        && !value.is_empty()
        && value.len() <= 128
        && value != "unknown"
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:".contains(&byte))
}
fn sha(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn bounded_text(value: &str, max_len: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= max_len
        && !value.starts_with('-')
        && !value
            .bytes()
            .any(|b| b == 0 || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) || b == 0x7f)
        && is_secret_free(value)
}
fn bounded_repo_path(value: &str) -> bool {
    if value.trim().is_empty()
        || value.len() > 512
        || value.starts_with('-')
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.contains('\\')
        || value.bytes().any(|b| b < 0x20 || b == 0x7f)
        || !is_secret_free(value)
    {
        return false;
    }
    let mut components = Path::new(value).components();
    let mut has_component = false;
    for component in &mut components {
        if !matches!(component, Component::Normal(_)) {
            return false;
        }
        has_component = true;
    }
    has_component
}
fn bounded_check_spec(value: &str) -> bool {
    bounded_text(value, 256) && crate::core::trajectory::parse_check_spec(value).is_ok()
}
fn normalize_host_administered_duties(
    duties: Option<&[String]>,
) -> Result<Vec<String>, DecapodError> {
    let Some(list) = duties else {
        return Ok(Vec::new());
    };
    if list.len() > MAX_HOST_DUTIES {
        return Err(invalid(
            "NATIVE_BOUNDARY_HOST_DUTIES_BUDGET: host_administered_duties exceeds budget",
        ));
    }
    let mut normalized = Vec::with_capacity(list.len());
    for duty in list {
        if !label(duty) || !ALLOWED_HOST_ADMINISTERED_DUTIES.contains(&duty.as_str()) {
            return Err(invalid(
                "NATIVE_BOUNDARY_UNSUPPORTED_HOST_DUTY: host_administered_duties may only declare bounded mechanical administration duties, never approval, trust, or per-effect bypass",
            ));
        }
        if !normalized.contains(duty) {
            normalized.push(duty.clone());
        }
    }
    Ok(normalized)
}
fn host_duties_authority() -> Value {
    json!({
        "classification": "declared_mechanical_administration_only",
        "grants_trust": false,
        "grants_approval": false,
        "waives_per_effect_admission": false,
        "waives_proof": false,
    })
}
fn validate_begin_run(
    prompt: &str,
    task_id: Option<&str>,
    query: Option<&str>,
    host_administered_duties: Option<&[String]>,
) -> Result<Vec<String>, DecapodError> {
    if prompt.trim().is_empty() {
        return Err(invalid("non-empty prompt required for begin_run"));
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err(invalid("prompt exceeds native boundary budget"));
    }
    if let Some(tid) = task_id
        && !label(tid)
    {
        return Err(invalid("explicit bounded task_id required"));
    }
    if let Some(q) = query
        && !bounded_text(q, 512)
    {
        return Err(invalid("bounded secret-free context query required"));
    }
    normalize_host_administered_duties(host_administered_duties)
}
fn validate_finalize(
    run_id: Option<&str>,
    checkpoint_id: Option<&str>,
    summary: Option<&str>,
    validate: Option<bool>,
) -> Result<bool, DecapodError> {
    if let Some(rid) = run_id
        && !label(rid)
    {
        return Err(invalid("bounded secret-free trajectory run_id required"));
    }
    match (checkpoint_id, summary) {
        (Some(cid), Some(sum)) => {
            if !label(cid) {
                return Err(invalid("bounded secret-free checkpoint_id required"));
            }
            if !bounded_text(sum, 512) {
                return Err(invalid("bounded secret-free checkpoint summary required"));
            }
        }
        (None, None) => {}
        _ => {
            return Err(invalid(
                "finalize checkpoint requires both checkpoint_id and summary",
            ));
        }
    }
    let run_validate = validate.unwrap_or(true);
    if !run_validate && run_id.is_none() && checkpoint_id.is_none() {
        return Err(invalid(
            "finalize requires at least one of run_id, checkpoint_id+summary, or validate=true",
        ));
    }
    Ok(run_validate)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FinalizeProofTruth {
    publication_ready: bool,
    merge_authorized: bool,
}

fn evaluate_canonical_validation_truth(
    exit_code: Option<i32>,
    validation_json: Option<&Value>,
) -> FinalizeProofTruth {
    let Some(report) = validation_json else {
        return FinalizeProofTruth {
            publication_ready: false,
            merge_authorized: false,
        };
    };
    let scope_allows_publication = !matches!(
        report.get("scope").and_then(Value::as_str),
        Some("ci_local" | "pre_build" | "project_prerequisites")
    );
    let publication_ready = exit_code == Some(0)
        && scope_allows_publication
        && report.get("status").and_then(Value::as_str) == Some("pass")
        && report.get("publication_ready").and_then(Value::as_bool) == Some(true)
        && report.pointer("/readiness/ready").and_then(Value::as_bool) == Some(true)
        && report
            .pointer("/readiness/proof_ready")
            .and_then(Value::as_bool)
            == Some(true)
        && report
            .pointer("/readiness/blockers")
            .and_then(Value::as_array)
            .is_some_and(|blockers| blockers.is_empty());
    let merge_authorized = publication_ready
        && report.get("merge_authorized").and_then(Value::as_bool) == Some(true)
        && report.get("forge_admitted").and_then(Value::as_bool) == Some(true);
    FinalizeProofTruth {
        publication_ready,
        merge_authorized,
    }
}

fn rpc_args(op: &str, params: Value) -> Vec<String> {
    vec![
        "rpc".into(),
        "--op".into(),
        op.into(),
        "--params".into(),
        params.to_string(),
    ]
}

fn arguments(boundary: &Boundary) -> Result<Vec<String>, DecapodError> {
    Ok(match boundary {
        Boundary::Prompt { .. } => {
            return Err(invalid("prompt uses the existing in-process safety owner"));
        }
        Boundary::BeginRun { .. }
        | Boundary::Finalize { .. }
        | Boundary::ImportPortableObservation { .. }
        | Boundary::ExportPortableObservation { .. } => {
            return Err(invalid(
                "composite lifecycle and portable observation boundaries execute through explicit kernel handlers",
            ));
        }
        Boundary::Initialize => rpc_args("agent.init", json!({})),
        Boundary::Context { params } => rpc_args(
            "context.resolve",
            serde_json::to_value(params).map_err(|_| invalid("invalid context request"))?,
        ),
        Boundary::CreateTask { title, description } => {
            if title.trim().is_empty()
                || title.len() > 512
                || description.len() > 8192
                || title.starts_with('-')
            {
                return Err(invalid("invalid bounded task intent"));
            }
            vec![
                "todo".into(),
                "add".into(),
                title.clone(),
                "--description".into(),
                description.clone(),
                "--format".into(),
                "json".into(),
            ]
        }
        Boundary::ClaimTask { task_id } => {
            if !label(task_id) {
                return Err(invalid("explicit task id required"));
            }
            vec![
                "todo".into(),
                "claim".into(),
                "--id".into(),
                task_id.clone(),
            ]
        }
        Boundary::Workspace { branch } => {
            if !branch.starts_with("agent/")
                || branch.len() > 256
                || branch.contains("..")
                || !branch
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/_-".contains(&c))
            {
                return Err(invalid("workspace requires an explicit agent branch"));
            }
            vec![
                "workspace".into(),
                "ensure".into(),
                "--branch".into(),
                branch.clone(),
            ]
        }
        Boundary::WorkspaceAttach {
            task_id,
            external_ref,
        } => {
            if !label(task_id) {
                return Err(invalid("explicit task id required for workspace attach"));
            }
            if let Some(ext) = external_ref.as_deref()
                && !label(ext)
            {
                return Err(invalid("external_ref must be a bounded secret-free label"));
            }
            let mut params = json!({ "task_id": task_id });
            if let Some(ext) = external_ref {
                params["external_ref"] = json!(ext);
            }
            rpc_args("workspace.attach", params)
        }
        Boundary::WorkspaceDetach => rpc_args("workspace.detach", json!({})),
        Boundary::ToolAdmission { reflection } | Boundary::Escalation { reflection } => {
            rpc_args("mentor.obligations", json!({"reflection": reflection}))
        }
        Boundary::ToolResult {
            run_id,
            observation_sha256,
            exit_code,
        } => {
            if !label(run_id) || !sha(observation_sha256) {
                return Err(invalid(
                    "bounded trajectory id and observation digest required",
                ));
            }
            vec![
                "govern".into(),
                "trajectory".into(),
                "record".into(),
                "--run-id".into(),
                run_id.clone(),
                "--evidence".into(),
                format!(
                    "host_reported_tool_result:sha256:{observation_sha256}:exit:{exit_code}; not independently verified execution or completion"
                ),
            ]
        }
        Boundary::RecordEvidence {
            run_id,
            modified_files,
            checks,
            observations,
            observation_sha256,
        } => {
            if !label(run_id) {
                return Err(invalid("bounded secret-free trajectory run_id required"));
            }
            if modified_files.len() > MAX_BATCH_ITEMS
                || checks.len() > MAX_BATCH_ITEMS
                || observations.len() > MAX_BATCH_ITEMS
            {
                return Err(invalid(
                    "record_evidence batch exceeds native boundary budget",
                ));
            }
            if modified_files.is_empty()
                && checks.is_empty()
                && observations.is_empty()
                && observation_sha256.is_none()
            {
                return Err(invalid(
                    "record_evidence requires at least one modified_file, check, observation, or observation_sha256",
                ));
            }
            for file in modified_files {
                if !bounded_repo_path(file) {
                    return Err(invalid(
                        "record_evidence requires bounded secret-free relative file paths",
                    ));
                }
            }
            for check in checks {
                if !bounded_check_spec(check) {
                    return Err(invalid(
                        "record_evidence requires bounded secret-free checks in name=status form",
                    ));
                }
            }
            for observation in observations {
                if !bounded_text(observation, 1024) {
                    return Err(invalid(
                        "record_evidence requires bounded secret-free observations",
                    ));
                }
            }
            if let Some(digest) = observation_sha256
                && !sha(digest)
            {
                return Err(invalid(
                    "record_evidence requires 64-hex observation_sha256",
                ));
            }
            let mut args = vec![
                "govern".into(),
                "trajectory".into(),
                "record".into(),
                "--run-id".into(),
                run_id.clone(),
            ];
            for file in modified_files {
                args.push("--modified-file".into());
                args.push(file.clone());
            }
            for check in checks {
                args.push("--check".into());
                args.push(check.clone());
            }
            for observation in observations {
                args.push("--evidence".into());
                args.push(format!(
                    "host_reported_observation:{observation}; not independently verified completion"
                ));
            }
            let provenance = match observation_sha256 {
                Some(digest) => {
                    format!("{HOST_REPORTED_EVIDENCE_PROVENANCE} (sha256:{digest})")
                }
                None => HOST_REPORTED_EVIDENCE_PROVENANCE.into(),
            };
            args.push("--evidence".into());
            args.push(provenance);
            args
        }
        Boundary::Completion => vec!["validate".into(), "--format".into(), "json".into()],
        Boundary::Resume {
            run_id,
            checkpoint_id,
        } => {
            if !label(run_id) || !label(checkpoint_id) {
                return Err(invalid("explicit resume identities required"));
            }
            vec![
                "govern".into(),
                "trajectory".into(),
                "verify-resume".into(),
                "--run-id".into(),
                run_id.clone(),
                "--checkpoint-id".into(),
                checkpoint_id.clone(),
            ]
        }
    })
}

struct KernelContext<'a> {
    kernel: &'a Path,
    root: &'a Path,
    agent_id: &'a str,
    deadline: Instant,
}

struct KernelInvocation {
    json: Option<Value>,
    exit_code: Option<i32>,
    redacted_stderr: String,
}

fn remaining_timeout(deadline: Instant) -> Result<Duration, DecapodError> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| {
            invalid(
                "NATIVE_BOUNDARY_INCOMPLETE: native boundary deadline exhausted before step completion; no success receipt",
            )
        })
}

fn invoke_kernel(
    ctx: &KernelContext<'_>,
    args: &[String],
) -> Result<KernelInvocation, DecapodError> {
    let timeout = remaining_timeout(ctx.deadline)?;
    let capture = Command::new(ctx.kernel)
        .current_dir(ctx.root)
        .args(args)
        // Host environment variables must never bypass delegated custody or validation gates.
        .env_remove("DECAPOD_VALIDATE_SKIP_GIT_GATES")
        .env_remove("DECAPOD_VALIDATE_SKIP_TOOLING_GATES")
        .env("DECAPOD_AGENT_ID", ctx.agent_id)
        .bounded_capture(
            ProcessLimits {
                timeout,
                max_output_bytes: 1024 * 1024,
            },
            &Cancellation::default(),
        )?;
    if capture.termination != Termination::Exited {
        return Err(invalid(
            "NATIVE_BOUNDARY_INCOMPLETE: native process canceled, timed out or exceeded output budget; no success receipt",
        ));
    }
    let stdout = String::from_utf8_lossy(&capture.output.stdout);
    let json = serde_json::from_str::<Value>(&stdout).ok();
    Ok(KernelInvocation {
        json,
        exit_code: capture.output.status.code(),
        redacted_stderr: redact_output(&String::from_utf8_lossy(&capture.output.stderr)),
    })
}

fn join_stderr(parts: &[String]) -> String {
    parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

struct BoundaryOutcome {
    native_result: Value,
    native_exit_code: Option<i32>,
    kernel_execution_blocked: Option<bool>,
    redacted_stderr: String,
    publication_ready: bool,
    merge_authorized: bool,
}

fn execute_begin_run(
    ctx: &KernelContext<'_>,
    prompt: &str,
    task_id: Option<&str>,
    query: Option<&str>,
    host_administered_duties: Option<&[String]>,
) -> Result<BoundaryOutcome, DecapodError> {
    let duties = validate_begin_run(prompt, task_id, query, host_administered_duties)?;
    let eval_result = agent_eval::evaluate_prompt(prompt);
    let prompt_eval =
        serde_json::to_value(&eval_result).map_err(|_| invalid("invalid safety response"))?;
    if eval_result.status != agent_eval::EvalStatus::Allow {
        return Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "begin_run",
                "success": false,
                "blocked_at": "prompt_eval",
                "prompt_eval": prompt_eval,
                "init": Value::Null,
                "context": Value::Null,
                "per_effect_admission_still_required": true,
                "host_administered_duties": duties,
                "host_duties_authority": host_duties_authority(),
            }),
            native_exit_code: Some(1),
            kernel_execution_blocked: Some(true),
            redacted_stderr: String::new(),
            publication_ready: false,
            merge_authorized: false,
        });
    }

    let init_args = rpc_args("agent.init", json!({}));
    let init_inv = invoke_kernel(ctx, &init_args)?;
    let init_ok = init_inv.exit_code == Some(0)
        && init_inv
            .json
            .as_ref()
            .is_some_and(|v| v.get("success").and_then(Value::as_bool) != Some(false));
    let init_value = init_inv.json.unwrap_or_else(|| {
        json!({
            "success": false,
            "error": init_inv.redacted_stderr,
        })
    });
    if !init_ok {
        return Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "begin_run",
                "success": false,
                "blocked_at": "agent_init",
                "prompt_eval": prompt_eval,
                "init": init_value,
                "context": Value::Null,
                "per_effect_admission_still_required": true,
                "host_administered_duties": duties,
                "host_duties_authority": host_duties_authority(),
            }),
            native_exit_code: init_inv.exit_code.filter(|&c| c != 0).or(Some(1)),
            kernel_execution_blocked: Some(true),
            redacted_stderr: init_inv.redacted_stderr,
            publication_ready: false,
            merge_authorized: false,
        });
    }

    let context_params = crate::core::rpc::ContextResolveParams {
        task_id: task_id.map(ToString::to_string),
        op: None,
        touched_paths: None,
        intent_tags: None,
        query: query.map(ToString::to_string),
        limit: None,
        advisory_token_budget: None,
        as_of: None,
        evidence_plan: None,
        tier: None,
        host_administered_duties: None,
        inquisition_queries: None,
        display_mode: None,
    };
    let context_args = rpc_args(
        "context.resolve",
        serde_json::to_value(&context_params).map_err(|_| invalid("invalid context request"))?,
    );
    let ctx_inv = invoke_kernel(ctx, &context_args)?;
    let context_ok = ctx_inv.exit_code == Some(0)
        && ctx_inv
            .json
            .as_ref()
            .is_some_and(|v| v.get("success").and_then(Value::as_bool) != Some(false));
    let context_value = ctx_inv.json.unwrap_or_else(|| {
        json!({
            "success": false,
            "error": ctx_inv.redacted_stderr,
        })
    });
    let stderr = join_stderr(&[init_inv.redacted_stderr, ctx_inv.redacted_stderr]);
    Ok(BoundaryOutcome {
        native_result: json!({
            "stage": "begin_run",
            "success": context_ok,
            "blocked_at": (!context_ok).then_some("context_resolve"),
            "prompt_eval": prompt_eval,
            "init": init_value,
            "context": context_value,
            "per_effect_admission_still_required": true,
            "host_administered_duties": duties,
            "host_duties_authority": host_duties_authority(),
        }),
        native_exit_code: if context_ok {
            Some(0)
        } else {
            ctx_inv.exit_code.filter(|&c| c != 0).or(Some(1))
        },
        kernel_execution_blocked: (!context_ok).then_some(true),
        redacted_stderr: stderr,
        publication_ready: false,
        merge_authorized: false,
    })
}

fn execute_record_evidence(
    ctx: &KernelContext<'_>,
    run_id: &str,
    boundary: &Boundary,
) -> Result<BoundaryOutcome, DecapodError> {
    let args = arguments(boundary)?;
    let inv = invoke_kernel(ctx, &args)?;
    let ok = inv.exit_code == Some(0) && inv.json.is_some();
    if ok {
        Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "record_evidence",
                "success": true,
                "run_id": run_id,
                "evidence_provenance": HOST_REPORTED_EVIDENCE_PROVENANCE,
                "per_effect_admission_still_required": true,
                "trajectory": inv.json.unwrap_or(Value::Null),
            }),
            native_exit_code: Some(0),
            kernel_execution_blocked: None,
            redacted_stderr: inv.redacted_stderr,
            publication_ready: false,
            merge_authorized: false,
        })
    } else {
        Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "record_evidence",
                "success": false,
                "blocked_at": "trajectory_record",
                "run_id": run_id,
                "evidence_provenance": HOST_REPORTED_EVIDENCE_PROVENANCE,
                "per_effect_admission_still_required": true,
                "trajectory": inv.json.unwrap_or(Value::Null),
                "error": inv.redacted_stderr,
            }),
            native_exit_code: inv.exit_code.filter(|&c| c != 0).or(Some(1)),
            kernel_execution_blocked: Some(true),
            redacted_stderr: inv.redacted_stderr,
            publication_ready: false,
            merge_authorized: false,
        })
    }
}

fn execute_finalize(
    ctx: &KernelContext<'_>,
    run_id: Option<&str>,
    checkpoint_id: Option<&str>,
    summary: Option<&str>,
    validate: Option<bool>,
) -> Result<BoundaryOutcome, DecapodError> {
    let run_validate = validate_finalize(run_id, checkpoint_id, summary, validate)?;
    let mut stderr_parts = Vec::new();
    let mut checkpoint_value = Value::Null;
    let mut trajectory_status_value = Value::Null;

    if let (Some(cid), Some(sum)) = (checkpoint_id, summary) {
        let args = vec![
            "govern".into(),
            "artifacts".into(),
            "checkpoint".into(),
            "--id".into(),
            cid.to_string(),
            "--summary".into(),
            sum.to_string(),
        ];
        let cp_inv = invoke_kernel(ctx, &args)?;
        stderr_parts.push(cp_inv.redacted_stderr.clone());
        let cp_ok = cp_inv.exit_code == Some(0) && cp_inv.json.is_some();
        checkpoint_value = cp_inv.json.unwrap_or_else(|| {
            json!({
                "status": "error",
                "error": cp_inv.redacted_stderr,
            })
        });
        if !cp_ok {
            return Ok(BoundaryOutcome {
                native_result: json!({
                    "stage": "finalize",
                    "success": false,
                    "verdict": "blocked",
                    "blocked_at": "checkpoint",
                    "per_effect_admission_bypassed": false,
                    "per_effect_admission_still_required": true,
                    "proof_fabricated": false,
                    "validation_executed": false,
                    "publication_ready": false,
                    "merge_authorized": false,
                    "checkpoint": checkpoint_value,
                    "trajectory_status": Value::Null,
                    "validation": Value::Null,
                    "recovery": {
                        "required_action": "repair_checkpoint_blocker",
                        "detail": cp_inv.redacted_stderr,
                    },
                }),
                native_exit_code: cp_inv.exit_code.filter(|&c| c != 0).or(Some(1)),
                kernel_execution_blocked: Some(true),
                redacted_stderr: join_stderr(&stderr_parts),
                publication_ready: false,
                merge_authorized: false,
            });
        }
    }

    if let Some(rid) = run_id {
        let args = vec![
            "govern".into(),
            "trajectory".into(),
            "status".into(),
            "--run-id".into(),
            rid.to_string(),
        ];
        let traj_inv = invoke_kernel(ctx, &args)?;
        stderr_parts.push(traj_inv.redacted_stderr.clone());
        let traj_ok = traj_inv.exit_code == Some(0) && traj_inv.json.is_some();
        trajectory_status_value = traj_inv.json.unwrap_or_else(|| {
            json!({
                "status": "error",
                "error": traj_inv.redacted_stderr,
            })
        });
        if !traj_ok {
            return Ok(BoundaryOutcome {
                native_result: json!({
                    "stage": "finalize",
                    "success": false,
                    "verdict": "blocked",
                    "blocked_at": "trajectory_status",
                    "per_effect_admission_bypassed": false,
                    "per_effect_admission_still_required": true,
                    "proof_fabricated": false,
                    "validation_executed": false,
                    "publication_ready": false,
                    "merge_authorized": false,
                    "checkpoint": checkpoint_value,
                    "trajectory_status": trajectory_status_value,
                    "validation": Value::Null,
                    "recovery": {
                        "required_action": "inspect_trajectory_status_blocker",
                        "detail": traj_inv.redacted_stderr,
                    },
                }),
                native_exit_code: traj_inv.exit_code.filter(|&c| c != 0).or(Some(1)),
                kernel_execution_blocked: Some(true),
                redacted_stderr: join_stderr(&stderr_parts),
                publication_ready: false,
                merge_authorized: false,
            });
        }
    }

    if !run_validate {
        return Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "finalize",
                "success": true,
                "verdict": "unverified_no_validation_run",
                "blocked_at": Value::Null,
                "per_effect_admission_bypassed": false,
                "per_effect_admission_still_required": true,
                "proof_fabricated": false,
                "validation_executed": false,
                "publication_ready": false,
                "merge_authorized": false,
                "checkpoint": checkpoint_value,
                "trajectory_status": trajectory_status_value,
                "validation": Value::Null,
                "recovery": {
                    "required_action": "run_canonical_validation",
                    "command": "decapod validate --format json",
                    "detail": "Validation was not executed during finalize; run canonical validation before claiming publication readiness.",
                },
            }),
            native_exit_code: Some(0),
            kernel_execution_blocked: None,
            redacted_stderr: join_stderr(&stderr_parts),
            publication_ready: false,
            merge_authorized: false,
        });
    }

    let validate_args = vec!["validate".into(), "--format".into(), "json".into()];
    let val_inv = invoke_kernel(ctx, &validate_args)?;
    stderr_parts.push(val_inv.redacted_stderr.clone());
    let truth = evaluate_canonical_validation_truth(val_inv.exit_code, val_inv.json.as_ref());
    let validation_value = val_inv.json.unwrap_or_else(|| {
        json!({
            "status": "fail",
            "publication_ready": false,
            "error": val_inv.redacted_stderr,
        })
    });
    let blockers = validation_value
        .pointer("/readiness/blockers")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let agent_guidance = validation_value
        .get("agent_guidance")
        .cloned()
        .or_else(|| {
            validation_value
                .pointer("/readiness/agent_guidance")
                .cloned()
        })
        .unwrap_or(Value::Null);
    if truth.publication_ready {
        let recovery = if truth.merge_authorized {
            json!({ "required_action": "none" })
        } else {
            json!({
                "required_action": "obtain_independent_merge_authorization",
                "detail": "Canonical validation proved publication readiness, not independent merge authorization.",
            })
        };
        Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "finalize",
                "success": true,
                "verdict": "publication_ready",
                "blocked_at": Value::Null,
                "per_effect_admission_bypassed": false,
                "per_effect_admission_still_required": true,
                "proof_fabricated": false,
                "validation_executed": true,
                "publication_ready": true,
                "merge_authorized": truth.merge_authorized,
                "checkpoint": checkpoint_value,
                "trajectory_status": trajectory_status_value,
                "validation": validation_value,
                "recovery": recovery,
            }),
            native_exit_code: Some(0),
            kernel_execution_blocked: None,
            redacted_stderr: join_stderr(&stderr_parts),
            publication_ready: true,
            merge_authorized: truth.merge_authorized,
        })
    } else {
        Ok(BoundaryOutcome {
            native_result: json!({
                "stage": "finalize",
                "success": false,
                "verdict": "blocked",
                "blocked_at": "validate",
                "per_effect_admission_bypassed": false,
                "per_effect_admission_still_required": true,
                "proof_fabricated": false,
                "validation_executed": true,
                "publication_ready": false,
                "merge_authorized": false,
                "checkpoint": checkpoint_value,
                "trajectory_status": trajectory_status_value,
                "validation": validation_value,
                "recovery": {
                    "required_action": "repair_validation_blockers_and_rerun",
                    "command": "decapod validate --format json",
                    "blockers": blockers,
                    "agent_guidance": agent_guidance,
                    "detail": val_inv.redacted_stderr,
                },
            }),
            native_exit_code: val_inv.exit_code.filter(|&c| c != 0).or(Some(1)),
            kernel_execution_blocked: Some(true),
            redacted_stderr: join_stderr(&stderr_parts),
            publication_ready: false,
            merge_authorized: false,
        })
    }
}

fn kernel_hash(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn execute(root: &Path, request: Request) -> Result<Response, DecapodError> {
    if request.schema_version != "decapod.native-boundary.v1"
        || !label(&request.agent_id)
        || request.timeout_seconds == 0
        || request.timeout_seconds > 7200
    {
        return Err(invalid(
            "NATIVE_BOUNDARY_IDENTITY_REQUIRED: provide explicit stable host agent_id, schema and bounded deadline; labels grant no trust or approval",
        ));
    }
    let kernel = std::env::current_exe()?;
    let before = kernel_hash(&kernel)?;
    let deadline = Instant::now() + Duration::from_secs(request.timeout_seconds);
    let ctx = KernelContext {
        kernel: &kernel,
        root,
        agent_id: &request.agent_id,
        deadline,
    };
    let boundary = match &request.boundary {
        Boundary::Prompt { .. } => "prompt",
        Boundary::Initialize => "initialize",
        Boundary::Context { .. } => "context",
        Boundary::CreateTask { .. } => "create_task",
        Boundary::ClaimTask { .. } => "claim_task",
        Boundary::Workspace { .. } => "workspace",
        Boundary::WorkspaceAttach { .. } => "workspace_attach",
        Boundary::WorkspaceDetach => "workspace_detach",
        Boundary::ToolAdmission { .. } => "tool_admission",
        Boundary::ToolResult { .. } => "tool_result",
        Boundary::Escalation { .. } => "escalation",
        Boundary::Completion => "completion",
        Boundary::Resume { .. } => "resume",
        Boundary::BeginRun { .. } => "begin_run",
        Boundary::RecordEvidence { .. } => "record_evidence",
        Boundary::Finalize { .. } => "finalize",
        Boundary::ImportPortableObservation { .. } => "import_portable_observation",
        Boundary::ExportPortableObservation { .. } => "export_portable_observation",
    }
    .to_string();

    let outcome = match &request.boundary {
        Boundary::Prompt { text } => {
            if text.len() > MAX_PROMPT_BYTES {
                return Err(invalid("prompt exceeds native boundary budget"));
            }
            let result = agent_eval::evaluate_prompt(text);
            let code = if result.status == agent_eval::EvalStatus::Allow {
                0
            } else {
                1
            };
            let native_result =
                serde_json::to_value(result).map_err(|_| invalid("invalid safety response"))?;
            let kernel_execution_blocked = native_result
                .pointer("/result/reflection/execution_blocked")
                .and_then(Value::as_bool);
            BoundaryOutcome {
                native_result,
                native_exit_code: Some(code),
                kernel_execution_blocked,
                redacted_stderr: String::new(),
                publication_ready: false,
                merge_authorized: false,
            }
        }
        Boundary::BeginRun {
            prompt,
            task_id,
            query,
            host_administered_duties,
        } => execute_begin_run(
            &ctx,
            prompt,
            task_id.as_deref(),
            query.as_deref(),
            host_administered_duties.as_deref(),
        )?,
        Boundary::RecordEvidence { run_id, .. } => {
            execute_record_evidence(&ctx, run_id, &request.boundary)?
        }
        Boundary::Finalize {
            run_id,
            checkpoint_id,
            summary,
            validate,
        } => execute_finalize(
            &ctx,
            run_id.as_deref(),
            checkpoint_id.as_deref(),
            summary.as_deref(),
            *validate,
        )?,
        Boundary::ImportPortableObservation {
            raw_envelope_json,
            trusted_signers,
            local_context,
            verifier_available,
        } => {
            let data_root = root.join(".decapod/data");
            let imported = if *verifier_available {
                crate::core::interop::portable_observation::import_portable_observation(
                    &data_root,
                    raw_envelope_json.as_bytes(),
                    trusted_signers,
                    local_context,
                    &crate::core::interop::portable_observation::RingEd25519Verifier,
                )?
            } else {
                crate::core::interop::portable_observation::import_portable_observation(
                    &data_root,
                    raw_envelope_json.as_bytes(),
                    trusted_signers,
                    local_context,
                    &crate::core::interop::portable_observation::UnavailableObservationVerifier,
                )?
            };
            let native_result = json!({
                "stage": "import_portable_observation",
                "success": true,
                "evidence_provenance": HOST_REPORTED_EVIDENCE_PROVENANCE,
                "per_effect_admission_still_required": true,
                "observation": imported,
                "compatibility": crate::core::interop::portable_observation::compatibility_report(),
            });
            BoundaryOutcome {
                native_result,
                native_exit_code: Some(0),
                kernel_execution_blocked: None,
                redacted_stderr: String::new(),
                publication_ready: false,
                merge_authorized: false,
            }
        }
        Boundary::ExportPortableObservation {
            raw_envelope_sha256,
        } => {
            let data_root = root.join(".decapod/data");
            let (raw_bytes, record) =
                crate::core::interop::portable_observation::export_portable_observation(
                    &data_root,
                    raw_envelope_sha256,
                )?;
            let raw_envelope_json = String::from_utf8(raw_bytes).map_err(|_| {
                invalid("PORTABLE_OBSERVATION_STORAGE_CORRUPT: non-UTF-8 stored envelope")
            })?;
            let native_result = json!({
                "stage": "export_portable_observation",
                "success": true,
                "raw_envelope_json": raw_envelope_json,
                "observation": record,
                "compatibility": crate::core::interop::portable_observation::compatibility_report(),
            });
            BoundaryOutcome {
                native_result,
                native_exit_code: Some(0),
                kernel_execution_blocked: None,
                redacted_stderr: String::new(),
                publication_ready: false,
                merge_authorized: false,
            }
        }
        _ => {
            let args = arguments(&request.boundary)?;
            let inv = invoke_kernel(&ctx, &args)?;
            let native_result = inv.json.ok_or_else(|| {
                invalid(
                    "NATIVE_BOUNDARY_INVALID_RESPONSE: preserve native diagnostics privately; no structured kernel response",
                )
            })?;
            let kernel_execution_blocked = native_result
                .pointer("/result/reflection/execution_blocked")
                .and_then(Value::as_bool);
            BoundaryOutcome {
                native_result,
                native_exit_code: inv.exit_code,
                kernel_execution_blocked,
                redacted_stderr: inv.redacted_stderr,
                publication_ready: false,
                merge_authorized: false,
            }
        }
    };
    if kernel_hash(&kernel)? != before {
        return Err(invalid(
            "NATIVE_BOUNDARY_KERNEL_CHANGED: retry with one pinned kernel",
        ));
    }
    Ok(Response {
        schema_version: "decapod.native-boundary-result.v1",
        agent_id: request.agent_id,
        boundary,
        kernel_sha256: before,
        native_exit_success: outcome.native_exit_code == Some(0),
        native_exit_code: outcome.native_exit_code,
        kernel_execution_blocked: outcome.kernel_execution_blocked,
        native_result: outcome.native_result,
        redacted_stderr: outcome.redacted_stderr,
        publication_ready: outcome.publication_ready,
        merge_authorized: outcome.merge_authorized,
        limitations: "Cooperative caller must invoke every boundary and deliver returned context before tool use. Native exit status is an observation, not completion/admission authority. Host tool-result digests and batch evidence declarations are host-reported, not independent execution proof; this adapter does not execute arbitrary tools, authenticate human intent, intercept unrestricted shell/forge actions, bypass per-effect admission, or prove model delivery. Existing native owners retain custody, reflection, proof and resume decisions.",
    })
}

pub fn run(root: &Path, cli: Cli) -> Result<(), DecapodError> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(cli.input)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.nlink() != 1 {
            return Err(invalid("request must be a private regular file"));
        }
    }
    if !file.metadata()?.is_file() || file.metadata()?.len() > 1024 * 1024 {
        return Err(invalid("bounded regular native request required"));
    }
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err(invalid("native request exceeds byte budget"));
    }
    let request =
        serde_json::from_slice(&bytes).map_err(|_| invalid("invalid native boundary request"))?;
    let response = execute(root, request)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&response)
            .map_err(|_| invalid("invalid native boundary response"))?
    );
    if !response.native_exit_success
        || response
            .native_result
            .get("success")
            .and_then(Value::as_bool)
            == Some(false)
        || response.kernel_execution_blocked == Some(true)
    {
        return Err(invalid(
            "NATIVE_BOUNDARY_NOT_ADMITTED: inspect the original native result; no gate was waived",
        ));
    }
    Ok(())
}

// ============================================================================
// READ-ONLY PROJECT LIFECYCLE DISCOVERY & HOST GOVERNANCE ENTRY (#2144)
// ============================================================================

pub const HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION: &str = "decapod.host-lifecycle-discovery.v1";

/// Six-state read-only project lifecycle classification for independently
/// implemented agent hosts (#2144).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProjectLifecycleState {
    UntrustedProject,
    UninitializedProject,
    ManagedCompatibleLocal,
    StaleOrIncompatibleInstallation {
        observed_release: String,
        expected_release: String,
    },
    ReadOnlyEnvironment,
    RequiresAuthorizedCloudAccess {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cloud_repo: Option<String>,
    },
}

/// Strictly read-only project lifecycle discovery report (#2144).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectLifecycleDiscovery {
    pub schema_version: String,
    /// Always `true`: discovery never mutates the repository or creates databases.
    pub discovery_is_read_only: bool,
    /// Always `false`: discovery never implies permission to initialize or mutate.
    pub discovery_grants_mutation_permission: bool,
    pub state: ProjectLifecycleState,
    pub is_git_repository: bool,
    pub has_decapod_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_release: Option<String>,
    pub backend_kind: String,
    pub recommended_host_action: String,
}

/// Host entry request evaluated fail-closed against read-only discovery (#2144).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostGovernanceEntryRequest {
    pub project_trusted: bool,
    pub expected_release: String,
    pub explicit_init_permitted: bool,
    pub cloud_authorization_present: bool,
}

/// Fail-closed host governance entry verdict preserving CLI/library parity (#2144).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostGovernanceEntryOutcome {
    pub admitted: bool,
    pub reason_code: String,
    pub action: String,
    pub discovery: ProjectLifecycleDiscovery,
}

fn read_observed_release_readonly(project_root: &Path) -> Option<String> {
    // Check `.decapod/managed/.manifest.json` first, then `AGENTS.md` release header.
    let manifest_path = project_root.join(".decapod/managed/.manifest.json");
    if let Ok(raw) = std::fs::read_to_string(&manifest_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(rel) = val
            .get("decapod_release")
            .or_else(|| val.get("release"))
            .or_else(|| val.get("version"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(rel.to_string());
    }
    let agents_path = project_root.join("AGENTS.md");
    if let Ok(raw) = std::fs::read_to_string(&agents_path) {
        for line in raw.lines().take(8) {
            if let Some(rest) = line.trim().strip_prefix("<!-- decapod-release:")
                && let Some(ver) = rest.strip_suffix("-->")
            {
                let v = ver.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn path_is_read_only_dir(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.permissions().readonly())
        .unwrap_or(false)
}

/// Inspect a project directory strictly read-only to classify its Decapod governance
/// lifecycle state without creating files, directories, or SQLite stores (#2144).
pub fn discover_project_lifecycle_state(
    project_root: &Path,
    expected_release: &str,
    project_trusted: bool,
) -> ProjectLifecycleDiscovery {
    let expected = expected_release.trim().to_string();
    let is_git_repository = project_root.join(".git").exists();

    if !project_trusted {
        return ProjectLifecycleDiscovery {
            schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
            discovery_is_read_only: true,
            discovery_grants_mutation_permission: false,
            state: ProjectLifecycleState::UntrustedProject,
            is_git_repository,
            has_decapod_config: false,
            observed_release: None,
            backend_kind: "none".to_string(),
            recommended_host_action:
                "Refuse automatic initialization or governance entry until the user trusts this project."
                    .to_string(),
        };
    }

    let config_path = project_root.join(".decapod/config.toml");
    let has_decapod_config = config_path.is_file();
    let observed_release = read_observed_release_readonly(project_root);

    let decapod_dir = project_root.join(".decapod");
    if path_is_read_only_dir(project_root)
        || (decapod_dir.exists() && path_is_read_only_dir(&decapod_dir))
    {
        return ProjectLifecycleDiscovery {
            schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
            discovery_is_read_only: true,
            discovery_grants_mutation_permission: false,
            state: ProjectLifecycleState::ReadOnlyEnvironment,
            is_git_repository,
            has_decapod_config,
            observed_release,
            backend_kind: if has_decapod_config {
                "unknown".to_string()
            } else {
                "none".to_string()
            },
            recommended_host_action:
                "Environment is read-only; allow read-only inspection only and refuse initialization/mutations."
                    .to_string(),
        };
    }

    if !has_decapod_config {
        return ProjectLifecycleDiscovery {
            schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
            discovery_is_read_only: true,
            discovery_grants_mutation_permission: false,
            state: ProjectLifecycleState::UninitializedProject,
            is_git_repository,
            has_decapod_config: false,
            observed_release,
            backend_kind: "none".to_string(),
            recommended_host_action:
                "Project is uninitialized; request explicit initialization permission before running `decapod init`."
                    .to_string(),
        };
    }

    // Parse config read-only to detect Cloud vs Local backend without opening SQLite.
    let mut is_cloud = false;
    let mut cloud_repo: Option<String> = None;
    if let Ok(raw_cfg) = std::fs::read_to_string(&config_path)
        && let Ok(parsed) = toml::from_str::<toml::Value>(&raw_cfg)
    {
        let backend_val = parsed
            .get("repo")
            .and_then(|r| r.get("backend"))
            .or_else(|| parsed.get("storage").and_then(|s| s.get("backend")))
            .or_else(|| parsed.get("backend").and_then(|b| b.get("mode")))
            .or_else(|| parsed.get("cloud").and_then(|c| c.get("mode")))
            .and_then(toml::Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let cloud_enabled = parsed
            .get("cloud")
            .and_then(|c| c.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        if backend_val.as_deref() == Some("cloud") || cloud_enabled {
            is_cloud = true;
            cloud_repo = parsed
                .get("cloud")
                .and_then(|c| c.get("repository").or_else(|| c.get("project_id")))
                .and_then(toml::Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
    }

    if is_cloud {
        return ProjectLifecycleDiscovery {
            schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
            discovery_is_read_only: true,
            discovery_grants_mutation_permission: false,
            state: ProjectLifecycleState::RequiresAuthorizedCloudAccess { cloud_repo },
            is_git_repository,
            has_decapod_config: true,
            observed_release,
            backend_kind: "cloud".to_string(),
            recommended_host_action:
                "Repository requires existing authorized Cloud access; never fall back to silent local SQLite."
                    .to_string(),
        };
    }

    if !expected.is_empty()
        && let Some(obs) = observed_release.as_deref()
        && obs != expected
    {
        return ProjectLifecycleDiscovery {
            schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
            discovery_is_read_only: true,
            discovery_grants_mutation_permission: false,
            state: ProjectLifecycleState::StaleOrIncompatibleInstallation {
                observed_release: obs.to_string(),
                expected_release: expected,
            },
            is_git_repository,
            has_decapod_config: true,
            observed_release,
            backend_kind: "local".to_string(),
            recommended_host_action:
                "Repository release differs from pinned host kernel; reconcile or upgrade through governed session/entrypoints."
                    .to_string(),
        };
    }

    ProjectLifecycleDiscovery {
        schema_version: HOST_LIFECYCLE_DISCOVERY_SCHEMA_VERSION.to_string(),
        discovery_is_read_only: true,
        discovery_grants_mutation_permission: false,
        state: ProjectLifecycleState::ManagedCompatibleLocal,
        is_git_repository,
        has_decapod_config: true,
        observed_release,
        backend_kind: "local".to_string(),
        recommended_host_action:
            "Enter existing managed local repository via `decapod session acquire` and `decapod rpc --op agent.init`."
                .to_string(),
    }
}

/// Evaluate whether an embedding host may enter or initialize governance for `project_root` (#2144).
pub fn evaluate_host_governance_entry(
    project_root: &Path,
    request: &HostGovernanceEntryRequest,
) -> HostGovernanceEntryOutcome {
    let discovery = discover_project_lifecycle_state(
        project_root,
        &request.expected_release,
        request.project_trusted,
    );
    match &discovery.state {
        ProjectLifecycleState::UntrustedProject => HostGovernanceEntryOutcome {
            admitted: false,
            reason_code: "HOST_LIFECYCLE_UNTRUSTED_PROJECT".to_string(),
            action: "refused".to_string(),
            discovery,
        },
        ProjectLifecycleState::ReadOnlyEnvironment => HostGovernanceEntryOutcome {
            admitted: false,
            reason_code: "HOST_LIFECYCLE_READ_ONLY_ENV".to_string(),
            action: "refused".to_string(),
            discovery,
        },
        ProjectLifecycleState::StaleOrIncompatibleInstallation { .. } => {
            HostGovernanceEntryOutcome {
                admitted: false,
                reason_code: "HOST_LIFECYCLE_INCOMPATIBLE_RELEASE".to_string(),
                action: "refused".to_string(),
                discovery,
            }
        }
        ProjectLifecycleState::RequiresAuthorizedCloudAccess { .. } => {
            if request.cloud_authorization_present {
                HostGovernanceEntryOutcome {
                    admitted: true,
                    reason_code: "HOST_LIFECYCLE_CLOUD_ADMITTED".to_string(),
                    action: "enter_existing_cloud".to_string(),
                    discovery,
                }
            } else {
                HostGovernanceEntryOutcome {
                    admitted: false,
                    reason_code: "HOST_LIFECYCLE_CLOUD_AUTH_REQUIRED".to_string(),
                    action: "refused".to_string(),
                    discovery,
                }
            }
        }
        ProjectLifecycleState::UninitializedProject => {
            if request.explicit_init_permitted {
                HostGovernanceEntryOutcome {
                    admitted: true,
                    reason_code: "HOST_LIFECYCLE_INIT_PERMITTED".to_string(),
                    action: "init_required_and_permitted".to_string(),
                    discovery,
                }
            } else {
                HostGovernanceEntryOutcome {
                    admitted: false,
                    reason_code: "HOST_LIFECYCLE_INIT_PERMISSION_REQUIRED".to_string(),
                    action: "refused".to_string(),
                    discovery,
                }
            }
        }
        ProjectLifecycleState::ManagedCompatibleLocal => HostGovernanceEntryOutcome {
            admitted: true,
            reason_code: "HOST_LIFECYCLE_LOCAL_ADMITTED".to_string(),
            action: "enter_existing".to_string(),
            discovery,
        },
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/core/native_boundary_tests.rs"]
mod tests;
